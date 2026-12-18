#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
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

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);

static void bump(uint64_t slot, uint64_t amount) {
    if (active == 1 && counter) {
        __atomic_fetch_add(&counter[slot], amount, __ATOMIC_RELAXED);
    }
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
    active = 1;
}

void *malloc(size_t size) {
    bump(0, 1);
    return __libc_malloc(size);
}

void *calloc(size_t count, size_t size) {
    bump(0, 1);
    return __libc_calloc(count, size);
}

void *realloc(void *ptr, size_t size) {
    bump(0, 1);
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
