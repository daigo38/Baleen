#pragma once
#include <stdint.h>
#include <stdbool.h>

typedef struct STScan STScan;
typedef struct {
    uint64_t bytes, shared, logical, files, digest, recent;
    uint64_t idle7, idle30, idle90, idle180, ageUnknown;
    int64_t accessed, modified;
    uint32_t days, errors;
} STStats;
typedef struct {
    int32_t group;
    bool explore;
} STAssignment;
typedef STAssignment (^STAssign)(const char *path, int32_t parent, bool directory, int64_t size, bool executable);
STScan *st_new(int64_t now);
void st_free(STScan *scan);
void st_cancel(STScan *scan);
bool st_stopped(STScan *scan);
uint64_t st_total(STScan *scan);
uint64_t st_skipped(STScan *scan);
uint64_t st_links(STScan *scan);
STStats st_stats(STScan *scan, int32_t group);
void st_walk(STScan *scan, const char *path, int32_t group, bool explore, STAssign decide);

typedef struct {
    uint64_t physical, used, wired, compressed, swap, swapOut, pageSize;
    int32_t pressure;
} STRam;
STRam st_memory(void);
typedef struct {
    uint32_t busy, idle;
} STTicks;
int st_ticks(STTicks *ticks, int max);
typedef struct {
    int32_t pid, ppid;
    uint32_t uid;
    uint64_t start, memory, time;
} STProcess;
typedef void (^STReadProcess)(STProcess process, const char *path);
int st_processes(STReadProcess emit);
bool st_process(int32_t pid, STProcess *process);
bool st_cwd(int32_t pid, char *path, int capacity);
typedef void (^STOpenPath)(const char *path);
bool st_open_paths(STOpenPath emit);
int st_background(int32_t pid, bool enable);
int st_background_state(int32_t pid);
