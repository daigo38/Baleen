#include "Metrics.h"
#include <sys/attr.h>
#include <sys/stat.h>
#include <sys/vnode.h>
#include <fcntl.h>
#include <limits.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <time.h>
#include <stdatomic.h>
#include <errno.h>

// Keep one record per aggregate and only retain inodes with multiple links.
typedef struct {
    ino_t inode;
    dev_t device;
} FileKey;
struct STScan {
    int64_t now, localStart;
    _Atomic bool cancelled;
    STStats *stats;
    size_t capacity;
    uint64_t total, errors, links;
    FileKey *seen;
    size_t slots, count;
};
STScan *st_new(int64_t now) {
    STScan *scan = calloc(1, sizeof(*scan));
    if (scan) {
        scan->now = now;
        struct tm today;
        time_t t = (time_t)now;
        localtime_r(&t, &today);
        scan->localStart = now - today.tm_hour * 3600 - today.tm_min * 60 - today.tm_sec;
    }
    return scan;
}
void st_free(STScan *s) {
    if (!s)
        return;
    free(s->stats);
    free(s->seen);
    free(s);
}
void st_cancel(STScan *s) {
    if (s)
        atomic_store(&s->cancelled, true);
}
bool st_stopped(STScan *s) { return !s || atomic_load(&s->cancelled); }
uint64_t st_total(STScan *s) { return s->total; }
uint64_t st_skipped(STScan *s) { return s->errors; }
uint64_t st_links(STScan *s) { return s->links; }
STStats st_stats(STScan *s, int32_t i) {
    return i < 0 || (size_t)i >= s->capacity ? (STStats){0} : s->stats[i];
}

static STStats *bucket(STScan *s, int32_t i) {
    if ((size_t)i >= s->capacity) {
        size_t n = (size_t)i * 2 + 128;
        void *buf = realloc(s->stats, n * sizeof(STStats));
        if (!buf) {
            st_cancel(s);
            return NULL;
        }
        s->stats = buf;
        memset(s->stats + s->capacity, 0, (n - s->capacity) * sizeof(STStats));
        s->capacity = n;
    }
    return &s->stats[i];
}

static void failed(STScan *s, int32_t i) {
    STStats *b = bucket(s, i);
    if (b)
        b->errors++;
    s->errors++;
}
static uint64_t mix(uint64_t x) {
    x ^= x >> 30;
    x *= UINT64_C(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x *= UINT64_C(0x94d049bb133111eb);
    return x ^ (x >> 31);
}
static FileKey *slot(STScan *s, FileKey key) {
    size_t j = mix(key.inode) & (s->slots - 1);
    while (s->seen[j].inode && (s->seen[j].inode != key.inode || s->seen[j].device != key.device))
        j = (j + 1) & (s->slots - 1);
    return &s->seen[j];
}
static bool first_link(STScan *s, FileKey key) {
    if (!s->slots || s->count * 4 >= s->slots * 3) {
        size_t oldSize = s->slots, newSize = oldSize ? oldSize * 2 : 1024;
        FileKey *old = s->seen;
        s->seen = calloc(newSize, sizeof(FileKey));
        if (!s->seen) {
            s->seen = old;
            st_cancel(s);
            return false;
        }
        s->slots = newSize;
        for (size_t j = 0; j < oldSize; j++)
            if (old[j].inode)
                *slot(s, old[j]) = old[j];
        free(old);
    }
    FileKey *p = slot(s, key);
    if (p->inode)
        return false;
    *p = key;
    s->count++;
    return true;
}

static void account(STScan *s, int32_t group, dev_t dev, uint64_t ino, uint32_t links, uint64_t allocated,
                    uint64_t logical, struct timespec mt, int64_t at, bool file) {
    STStats *b = bucket(s, group);
    if (!b)
        return;
    // Metadata only. Include directory changes, but never directory access times caused by enumeration.
    b->digest += mix(ino ^ mix(logical) ^ mix(mt.tv_sec) ^ (uint64_t)mt.tv_nsec);
    if (mt.tv_sec > b->modified)
        b->modified = mt.tv_sec;
    if (!file)
        return;
    if (at > b->accessed)
        b->accessed = at;
    int64_t age = at >= s->localStart ? 0 : (s->localStart - at + 86399) / 86400;
    if (at > 0 && at <= s->now && age < 30) {
        b->days |= (1u << age);
        b->recent++;
    }
    s->total++;
    b->files++;
    b->logical += logical;
    if (links > 1) {
        b->shared += allocated;
        if (!first_link(s, (FileKey){ino, dev}))
            return;
    }
    b->bytes += allocated;
    // A write is evidence of current use even when the filesystem has stale atimes.
    if (at <= 0 || mt.tv_sec <= 0) {
        b->ageUnknown += allocated;
        return;
    }
    int64_t activity = at > mt.tv_sec ? at : mt.tv_sec;
    int64_t inactive = s->now - activity;
    if (inactive >= 7 * 86400)
        b->idle7 += allocated;
    if (inactive >= 30 * 86400)
        b->idle30 += allocated;
    if (inactive >= 90 * 86400)
        b->idle90 += allocated;
    if (inactive >= 180 * 86400)
        b->idle180 += allocated;
}

// getattrlistbulk packs fields on 4-byte boundaries, including 64-bit times and sizes.
#pragma pack(push, 4)
typedef struct {
    uint32_t length;
    attribute_set_t attrs;
    uint32_t error;
    attrreference_t name;
    fsobj_type_t type;
    struct timespec modified;
    struct timespec accessed;
    uint32_t mode;
    uint32_t flags;
    uint64_t inode;
    union {
        uint32_t mount;
        uint32_t links;
    };
    off_t size;
    off_t allocated;
} Entry;
#pragma pack(pop)
static const struct attrlist fields = {
    .bitmapcount = ATTR_BIT_MAP_COUNT,
    .commonattr = ATTR_CMN_NAME | ATTR_CMN_OBJTYPE | ATTR_CMN_MODTIME | ATTR_CMN_ACCTIME | ATTR_CMN_ACCESSMASK |
                  ATTR_CMN_FLAGS |
                  ATTR_CMN_FILEID | ATTR_CMN_RETURNED_ATTRS | ATTR_CMN_ERROR,
    .dirattr = ATTR_DIR_MOUNTSTATUS,
    .fileattr = ATTR_FILE_LINKCOUNT | ATTR_FILE_TOTALSIZE | ATTR_FILE_ALLOCSIZE};

static void visit(STScan *s, int fd, dev_t dev, int32_t group, char *path, size_t length, bool explore,
                  STAssign decide, int depth) {
    if (depth > 192) {
        failed(s, group);
        return;
    }
    const size_t capacity = 32768;
    char *buf = malloc(capacity);
    if (!buf) {
        st_cancel(s);
        return;
    }
    struct attrlist request = fields;
    int count;
    while (!st_stopped(s)) {
        count = getattrlistbulk(fd, &request, buf, capacity, FSOPT_PACK_INVAL_ATTRS);
        if (count == 0)
            break;
        if (count < 0) {
            if (errno == EINTR)
                continue;
            failed(s, group);
            break;
        }
        char *p = buf;
        for (int i = 0; i < count && !st_stopped(s); ++i) {
            if ((size_t)(buf + capacity - p) < offsetof(Entry, size)) {
                failed(s, group);
                break;
            }
            const Entry *e = (const Entry *)p;
            if (e->length < offsetof(Entry, size) || e->length > (size_t)(buf + capacity - p)) {
                failed(s, group);
                break;
            }
            p += e->length;
            if (e->error || !(e->attrs.commonattr & ATTR_CMN_NAME)) {
                failed(s, group);
                continue;
            }
            if (e->attrs.dirattr & ATTR_DIR_MOUNTSTATUS && e->mount & DIR_MNTSTATUS_MNTPOINT) {
                failed(s, group);
                continue;
            }
            if (e->type == VLNK || (e->flags & SF_FIRMLINK)) {
                s->links++;
                continue;
            }
            if (e->type != VREG && e->type != VDIR)
                continue;
            if (e->type == VREG && e->length < sizeof(Entry)) {
                failed(s, group);
                continue;
            }
            const char *name = (const char *)&e->name + e->name.attr_dataoffset;
            if (name < (const char *)e || name >= p || !e->name.attr_length || e->name.attr_length > p - name ||
                name[e->name.attr_length - 1] != 0) {
                failed(s, group);
                continue;
            }
            size_t next = length + e->name.attr_length;
            bool directory = e->type == VDIR;
            STAssignment a = {group, explore};
            if (directory || explore) {
                if (next >= PATH_MAX) {
                    failed(s, group);
                    continue;
                }
                path[length] = '/';
                memcpy(path + length + 1, name, e->name.attr_length);
                if (explore)
                    a = decide(path, group, directory, directory ? 0 : e->size,
                               !directory && (e->attrs.commonattr & ATTR_CMN_ACCESSMASK) && (e->mode & 0111));
                path[length] = 0;
                if (a.group < 0)
                    continue;
            }
            if (directory) {
                int sub = openat(fd, name, O_RDONLY | O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC);
                if (sub < 0) {
                    failed(s, a.group);
                    continue;
                }
                struct stat st;
                if (fstat(sub, &st) || st.st_dev != dev || st.st_ino != e->inode) {
                    close(sub);
                    failed(s, a.group);
                    continue;
                }
                account(s, a.group, dev, e->inode, 0, 0, 0, e->modified, 0, false);
                path[length] = '/';
                visit(s, sub, dev, a.group, path, next, a.explore, decide, depth + 1);
                path[length] = 0;
                close(sub);
            } else {
                if ((e->attrs.fileattr & fields.fileattr) != fields.fileattr) {
                    failed(s, a.group);
                    continue;
                }
                account(s, a.group, dev, e->inode, e->links, e->allocated, e->size, e->modified,
                        e->accessed.tv_sec, true);
            }
        }
    }
    free(buf);
}

void st_walk(STScan *s, const char *name, int32_t group, bool explore, STAssign decide) {
    struct stat st;
    if (lstat(name, &st)) {
        failed(s, group);
        return;
    }
    if (S_ISLNK(st.st_mode)) {
        s->links++;
        return;
    }
    if (S_ISREG(st.st_mode)) {
        account(s, group, st.st_dev, st.st_ino, st.st_nlink, st.st_blocks * 512, st.st_size, st.st_mtimespec,
                st.st_atimespec.tv_sec, true);
    } else if (S_ISDIR(st.st_mode)) {
        char path[PATH_MAX];
        size_t length = strlcpy(path, name, sizeof(path));
        if (length >= sizeof(path)) {
            failed(s, group);
            return;
        }
        int fd = open(name, O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NOFOLLOW);
        if (fd < 0) {
            failed(s, group);
            return;
        }
        struct stat opened;
        if (fstat(fd, &opened) || opened.st_dev != st.st_dev || opened.st_ino != st.st_ino) {
            close(fd);
            failed(s, group);
            return;
        }
        account(s, group, st.st_dev, st.st_ino, 0, 0, 0, st.st_mtimespec, 0, false);
        visit(s, fd, st.st_dev, group, path, length, explore, decide, 0);
        close(fd);
    }
}
