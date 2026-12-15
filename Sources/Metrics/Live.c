#include "Metrics.h"
#include <sys/resource.h>
#include <sys/sysctl.h>
#include <sys/proc_info.h>
#include <sys/param.h>
#include <libproc.h>
#include <mach/mach.h>
#include <stdlib.h>
#include <unistd.h>
#include <errno.h>
#include <string.h>

STRam st_memory(void) {
    STRam r = {0};
    size_t size = sizeof(r.physical);
    sysctlbyname("hw.memsize", &r.physical, &size, NULL, 0);
    size = sizeof(r.pressure);
    sysctlbyname("kern.memorystatus_vm_pressure_level", &r.pressure, &size, NULL, 0);
    struct xsw_usage swap;
    size = sizeof(swap);
    if (!sysctlbyname("vm.swapusage", &swap, &size, NULL, 0))
        r.swap = swap.xsu_used;
    vm_statistics64_data_t v;
    mach_msg_type_number_t count = HOST_VM_INFO64_COUNT;
    mach_port_t host = mach_host_self();
    r.pageSize = vm_kernel_page_size;
    if (host_statistics64(host, HOST_VM_INFO64, (host_info64_t)&v, &count) == KERN_SUCCESS) {
        r.compressed = v.compressor_page_count * r.pageSize;
        r.wired = v.wire_count * r.pageSize;
        r.swapOut = v.swapouts * r.pageSize;
        uint64_t anon =
            v.internal_page_count > v.purgeable_count ? v.internal_page_count - v.purgeable_count : 0;
        r.used = r.compressed + r.wired + anon * r.pageSize;
    }
    mach_port_deallocate(mach_task_self(), host);
    return r;
}

int st_ticks(STTicks *ticks, int max) {
    natural_t count = 0;
    processor_info_array_t info = NULL;
    mach_msg_type_number_t size = 0;
    mach_port_t host = mach_host_self();
    kern_return_t result = host_processor_info(host, PROCESSOR_CPU_LOAD_INFO, &count, &info, &size);
    mach_port_deallocate(mach_task_self(), host);
    if (result != KERN_SUCCESS)
        return 0;
    int n = count > (natural_t)max ? max : (int)count;
    for (int i = 0; i < n; ++i) {
        integer_t *t = info + i * CPU_STATE_MAX;
        ticks[i] =
            (STTicks){(uint32_t)t[CPU_STATE_USER] + (uint32_t)t[CPU_STATE_NICE] + (uint32_t)t[CPU_STATE_SYSTEM],
                      (uint32_t)t[CPU_STATE_IDLE]};
    }
    vm_deallocate(mach_task_self(), (vm_address_t)info, size * sizeof(integer_t));
    return n;
}

bool st_process(int32_t pid, STProcess *p) {
    struct proc_bsdinfo b;
    struct rusage_info_v0 r;
    if (pid <= 0 || proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &b, sizeof(b)) != sizeof(b))
        return false;
    if (proc_pid_rusage(pid, RUSAGE_INFO_V0, (rusage_info_t *)&r) != 0)
        return false;
    *p = (STProcess){pid,
                     (int32_t)b.pbi_ppid,
                     b.pbi_uid,
                     b.pbi_start_tvsec * 1000000ULL + b.pbi_start_tvusec,
                     r.ri_phys_footprint,
                     r.ri_user_time + r.ri_system_time};
    return true;
}

static pid_t *pids(int *count) {
    int estimate = proc_listallpids(NULL, 0);
    if (estimate < 1)
        return NULL;
    int capacity = estimate + 512;
    pid_t *list = calloc(capacity, sizeof(pid_t));
    if (list)
        *count = proc_listallpids(list, capacity * sizeof(pid_t));
    return list;
}

int st_processes(STReadProcess emit) {
    int count = 0, skipped = 0;
    pid_t *list = pids(&count);
    if (!list || count <= 0) {
        free(list);
        return -1;
    }
    for (int i = 0; i < count; ++i) {
        STProcess p;
        char path[PROC_PIDPATHINFO_MAXSIZE];
        if (!st_process(list[i], &p) || proc_pidpath(p.pid, path, sizeof(path)) <= 0) {
            skipped++;
            continue;
        }
        emit(p, path);
    }
    free(list);
    return skipped;
}

bool st_cwd(int32_t pid, char *path, int capacity) {
    struct proc_vnodepathinfo v;
    if (proc_pidinfo(pid, PROC_PIDVNODEPATHINFO, 0, &v, sizeof(v)) != sizeof(v))
        return false;
    return strlcpy(path, v.pvi_cdir.vip_path, capacity) < (size_t)capacity;
}

bool st_open_paths(STOpenPath emit) {
    int count = 0;
    pid_t *list = pids(&count);
    if (!list || count <= 0) {
        free(list);
        return false;
    }
    for (int j = 0; j < count; ++j) {
        pid_t pid = list[j];
        char path[PROC_PIDPATHINFO_MAXSIZE];
        if (proc_pidpath(pid, path, sizeof(path)) > 0)
            emit(path);
        if (st_cwd(pid, path, sizeof(path)))
            emit(path);
        int bytes = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, NULL, 0);
        if (bytes <= 0)
            continue;
        bytes += 64 * sizeof(struct proc_fdinfo);
        struct proc_fdinfo *info = malloc(bytes);
        if (!info) {
            free(list);
            return false;
        }
        int n = proc_pidinfo(pid, PROC_PIDLISTFDS, 0, info, bytes);
        for (int i = 0; i < n / (int)sizeof(struct proc_fdinfo); i++) {
            if (info[i].proc_fdtype != PROX_FDTYPE_VNODE)
                continue;
            struct vnode_fdinfowithpath vnode;
            if (proc_pidfdinfo(pid, info[i].proc_fd, PROC_PIDFDVNODEPATHINFO, &vnode, sizeof(vnode)) ==
                sizeof(vnode))
                emit(vnode.pvip.vip_path);
        }
        free(info);
    }
    free(list);
    return true;
}

int st_background(int32_t pid, bool enable) {
    if (pid <= 1)
        return EINVAL;
    return setpriority(PRIO_DARWIN_PROCESS, pid, enable ? PRIO_DARWIN_BG : 0) ? errno : 0;
}
int st_background_state(int32_t pid) {
    // getpriority reads the policy set by the process itself, not an external adjustment.
    struct proc_bsdinfo info;
    if (proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, sizeof(info)) != sizeof(info))
        return -1;
    return (info.pbi_flags & PROC_FLAG_EXT_DARWINBG) ? 1 : 0;
}
