#define _GNU_SOURCE
#include <dlfcn.h>
#include <execinfo.h>
#include <fcntl.h>
#include <link.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

static volatile uint64_t *counter;
static void *(*next_memcpy)(void *, const void *, size_t);
static void *(*next_memmove)(void *, const void *, size_t);
static int active;
static int sites_fd = -1;
static uintptr_t main_start;
static uintptr_t main_end;
static __thread int in_hook;

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);

static int find_main(struct dl_phdr_info *info, size_t size, void *data) {
    (void)size;
    (void)data;
    if (info->dlpi_name && info->dlpi_name[0] != '\0') return 0;
    uintptr_t lo = UINTPTR_MAX;
    uintptr_t hi = 0;
    for (int i = 0; i < info->dlpi_phnum; i++) {
        if (info->dlpi_phdr[i].p_type != PT_LOAD) continue;
        uintptr_t start = info->dlpi_addr + info->dlpi_phdr[i].p_vaddr;
        uintptr_t end = start + info->dlpi_phdr[i].p_memsz;
        if (start < lo) lo = start;
        if (end > hi) hi = end;
    }
    main_start = lo;
    main_end = hi;
    return 1;
}

static void bump(uint64_t slot, uint64_t amount) {
    if (active == 1 && counter) {
        __atomic_fetch_add(&counter[slot], amount, __ATOMIC_RELAXED);
    }
}

static void log_alloc(void) {
    if (in_hook || active != 1 || !counter || sites_fd < 0 || main_end <= main_start) return;
    if (counter[3] == 0) return;
    uint64_t seq = __atomic_fetch_add(&counter[4], 1, __ATOMIC_RELAXED);
    if ((seq & 15) != 0) return;
    in_hook = 1;
    void *frames[12];
    int n = backtrace(frames, 12);
    uint64_t record[8] = {0};
    int out = 0;
    for (int i = 1; i < n && out < 8; i++) {
        uintptr_t address = (uintptr_t)frames[i];
        if (address >= main_start && address < main_end) {
            record[out++] = (uint64_t)(address - main_start);
        }
    }
    if (out > 0) {
        ssize_t ignored = write(sites_fd, record, sizeof(record));
        (void)ignored;
    }
    in_hook = 0;
}

__attribute__((constructor)) static void setup(void) {
    next_memcpy = dlsym(RTLD_NEXT, "memcpy");
    next_memmove = dlsym(RTLD_NEXT, "memmove");
    const char *path = getenv("LUPA_BENCH_COUNTER");
    if (!path || !*path) return;
    char exe[512];
    ssize_t n = readlink("/proc/self/exe", exe, sizeof(exe) - 1);
    if (n <= 0) return;
    exe[n] = '\0';
    const char *base = strrchr(exe, '/');
    base = base ? base + 1 : exe;
    if (strcmp(base, "lupa") != 0) return;
    int fd = open(path, O_RDWR);
    if (fd < 0) return;
    void *m = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    close(fd);
    if (m == MAP_FAILED) return;
    counter = (volatile uint64_t *)m;
    const char *sites = getenv("LUPA_BENCH_ALLOC_SITES");
    if (sites && *sites) {
        sites_fd = open(sites, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (sites_fd >= 0) dl_iterate_phdr(find_main, NULL);
    }
    active = 1;
}

void *malloc(size_t size) {
    if (in_hook) return __libc_malloc(size);
    bump(0, 1);
    log_alloc();
    return __libc_malloc(size);
}

void *calloc(size_t count, size_t size) {
    if (in_hook) return __libc_calloc(count, size);
    bump(0, 1);
    log_alloc();
    return __libc_calloc(count, size);
}

void *realloc(void *ptr, size_t size) {
    if (in_hook) return __libc_realloc(ptr, size);
    bump(0, 1);
    log_alloc();
    return __libc_realloc(ptr, size);
}

void *memcpy(void *dst, const void *src, size_t size) {
    bump(1, size);
    bump(2, 1);
    if (next_memcpy) return next_memcpy(dst, src, size);
    unsigned char *out = dst;
    const unsigned char *in = src;
    for (size_t i = 0; i < size; i++) out[i] = in[i];
    return dst;
}

void *memmove(void *dst, const void *src, size_t size) {
    bump(1, size);
    bump(2, 1);
    if (next_memmove) return next_memmove(dst, src, size);
    unsigned char *out = dst;
    const unsigned char *in = src;
    if (out < in) {
        for (size_t i = 0; i < size; i++) out[i] = in[i];
    } else {
        for (size_t i = size; i > 0; i--) out[i - 1] = in[i - 1];
    }
    return dst;
}
