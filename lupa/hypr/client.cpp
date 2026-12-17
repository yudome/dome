#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#include <dirent.h>

#include "../core/include/lupa_proto.h"
#include "lupa_feedback.h"

#define RING_MAGIC 0x6c7570612d72696eULL
#define RING_VERSION 1u

struct CachePadded {
    uint64_t value;
    char     pad[56];
} __attribute__((aligned(64)));

struct RingHeader {
    uint64_t     magic;
    uint32_t     version;
    uint32_t     elem_size;
    uint32_t     capacity;
    uint32_t     reserved;
    CachePadded  head;
    CachePadded  tail;
} __attribute__((aligned(64)));

static_assert(sizeof(RingHeader) == 192, "ring header");
static_assert(__builtin_offsetof(RingHeader, head) == 64, "ring head");
static_assert(__builtin_offsetof(RingHeader, tail) == 128, "ring tail");

struct ClientRing {
    int          shmFd;
    int          evtFd;
    uint8_t*     base;
    RingHeader*  hdr;
    size_t       len;
    uint32_t     capacity;
    uint64_t     pos;
};

static uint64_t nowNs() {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

static void die(const char* message) {
    fprintf(stderr, "lupa-test: %s: %s\n", message, strerror(errno));
    exit(1);
}

static int createRing(uint32_t capacity, struct ClientRing* ring, int producer) {
    memset(ring, 0, sizeof(*ring));
    ring->shmFd = memfd_create("lupa-ring", MFD_CLOEXEC);
    if (ring->shmFd < 0)
        return -1;
    ring->capacity = capacity;
    ring->len = sizeof(RingHeader) + (size_t)capacity * 64;
    if (ftruncate(ring->shmFd, (off_t)ring->len) != 0)
        return -1;
    void* raw = mmap(NULL, ring->len, PROT_READ | PROT_WRITE, MAP_SHARED, ring->shmFd, 0);
    if (raw == MAP_FAILED)
        return -1;
    ring->base = (uint8_t*)raw;
    ring->hdr = (RingHeader*)raw;
    ring->hdr->magic = RING_MAGIC;
    ring->hdr->version = RING_VERSION;
    ring->hdr->elem_size = 64;
    ring->hdr->capacity = capacity;
    ring->hdr->reserved = 0;
    __atomic_store_n(&ring->hdr->head.value, 0, __ATOMIC_RELAXED);
    __atomic_store_n(&ring->hdr->tail.value, 0, __ATOMIC_RELAXED);
    ring->evtFd = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
    if (ring->evtFd < 0)
        return -1;
    ring->pos = 0;
    (void)producer;
    return 0;
}

static int ringPush(struct ClientRing* ring, const void* record) {
    uint64_t tail = __atomic_load_n(&ring->hdr->tail.value, __ATOMIC_ACQUIRE);
    if (ring->pos - tail >= ring->capacity)
        return 0;
    uint64_t index = ring->pos & ((uint64_t)ring->capacity - 1);
    memcpy(ring->base + sizeof(RingHeader) + index * 64, record, 64);
    __atomic_store_n(&ring->hdr->head.value, ring->pos + 1, __ATOMIC_RELEASE);
    ++ring->pos;
    uint64_t one = 1;
    ssize_t ignored = write(ring->evtFd, &one, sizeof(one));
    (void)ignored;
    return 1;
}

static int ringPop(struct ClientRing* ring, void* record) {
    uint64_t head = __atomic_load_n(&ring->hdr->head.value, __ATOMIC_ACQUIRE);
    if (head == ring->pos)
        return 0;
    uint64_t index = ring->pos & ((uint64_t)ring->capacity - 1);
    memcpy(record, ring->base + sizeof(RingHeader) + index * 64, 64);
    __atomic_store_n(&ring->hdr->tail.value, ring->pos + 1, __ATOMIC_RELEASE);
    ++ring->pos;
    return 1;
}

static int connectSocket(const char* explicitPath) {
    char path[700];
    if (explicitPath && *explicitPath) {
        snprintf(path, sizeof(path), "%s", explicitPath);
    } else {
        const char* runtime = getenv("XDG_RUNTIME_DIR");
        if (!runtime || !*runtime)
            runtime = "/tmp";
        const char* signature = getenv("HYPRLAND_INSTANCE_SIGNATURE");
        path[0] = '\0';
        if (signature && *signature) {
            snprintf(path, sizeof(path), "%s/hypr/%s/lupa.sock", runtime, signature);
            if (access(path, F_OK) != 0)
                path[0] = '\0';
        }
        if (!path[0]) {
            char dirPath[384];
            snprintf(dirPath, sizeof(dirPath), "%s/hypr", runtime);
            DIR* dir = opendir(dirPath);
            if (dir) {
                struct dirent* entry;
                while ((entry = readdir(dir)) != NULL) {
                    if (entry->d_name[0] == '.')
                        continue;
                    char candidate[700];
                    snprintf(candidate, sizeof(candidate), "%s/%s/lupa.sock", dirPath, entry->d_name);
                    if (access(candidate, F_OK) == 0) {
                        snprintf(path, sizeof(path), "%s", candidate);
                        break;
                    }
                }
                closedir(dir);
            }
        }
        if (!path[0]) {
            fprintf(stderr, "lupa-test: no lupa.sock found\n");
            exit(1);
        }
    }
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0)
        die("socket");
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof(addr.sun_path)) {
        fprintf(stderr, "lupa-test: socket path too long\n");
        exit(1);
    }
    strncpy(addr.sun_path, path, sizeof(addr.sun_path) - 1);
    if (connect(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0)
        die("connect");
    return fd;
}

static uint16_t g_agent = 1;

static void sendOp(struct ClientRing* cmdRing, uint32_t kind, uint64_t window, float x, float y, uint32_t code, uint16_t flags, uint32_t reserved,
                   const void* payload, size_t payloadLen, uint64_t timestamp) {
    lupa_input_op op;
    memset(&op, 0, sizeof(op));
    op.kind = kind;
    op.agent = g_agent;
    op.flags = flags;
    op.window = window;
    op.timestamp_ns = timestamp;
    op.x = x;
    op.y = y;
    op.code = code;
    op.reserved = reserved;
    if (payload && payloadLen > 0) {
        if (payloadLen > sizeof(op.payload))
            payloadLen = sizeof(op.payload);
        memcpy(op.payload, payload, payloadLen);
    }
    if (!ringPush(cmdRing, &op)) {
        fprintf(stderr, "lupa-test: command ring full\n");
        exit(1);
    }
}

static uint64_t g_countAck;
static uint64_t g_countError;
static uint64_t g_countPhys;
static uint64_t g_countTouched;
static uint64_t g_countControl;
static uint64_t g_countFallback;

struct CaptureMeta {
    uint32_t streamId;
    uint64_t window;
    uint32_t capW, capH, cols, rows;
    float scale, tile;
    uint64_t ts;
};

static CaptureMeta g_metas[8];
static int g_metaCount;

static void storeCaptureMeta(const lupa_feedback& fb) {
    uint32_t vals[4] = {0, 0, 0, 0};
    memcpy(vals, fb.payload, sizeof(vals));
    CaptureMeta meta;
    memset(&meta, 0, sizeof(meta));
    meta.streamId = fb.code;
    meta.window = fb.window;
    meta.capW = vals[0];
    meta.capH = vals[1];
    meta.cols = vals[2];
    meta.rows = vals[3];
    meta.scale = fb.x;
    meta.tile = fb.y;
    meta.ts = fb.timestamp_ns;
    for (int i = 0; i < g_metaCount && i < 8; ++i) {
        if (g_metas[i].streamId == meta.streamId && g_metas[i].window == meta.window) {
            g_metas[i] = meta;
            return;
        }
    }
    if (g_metaCount < 8)
        g_metas[g_metaCount++] = meta;
    printf("capture_meta stream=%u window=0x%llx cap=%ux%u grid=%ux%u scale=%.2f tile=%.0f\n", meta.streamId, (unsigned long long)meta.window,
           meta.capW, meta.capH, meta.cols, meta.rows, meta.scale, meta.tile);
}
static uint64_t g_lastPhysKind;
static uint32_t g_lastPhysCode;
static uint16_t g_lastPhysFlags;
static float g_lastPhysX;
static float g_lastPhysY;
static uint64_t g_lastPhysWindow;
static int g_lastErrorCode;
static uint32_t g_lastErrorOp;
static uint32_t g_lastControlCode;

static int waitForAck(struct ClientRing* fbRing, uint64_t tag, int timeoutMs, double* latencyUs) {
    const uint64_t deadline = nowNs() + (uint64_t)timeoutMs * 1000000ULL;
    for (;;) {
        lupa_feedback fb;
        while (ringPop(fbRing, &fb)) {
            switch (fb.kind) {
                case LUPA_FB_ACK:
                    ++g_countAck;
                    if (fb.op_timestamp_ns == tag) {
                        if (latencyUs)
                            *latencyUs = (double)(nowNs() - tag) / 1000.0;
                        return 0;
                    }
                    break;
                case LUPA_FB_ERROR:
                    ++g_countError;
                    if (fb.op_timestamp_ns == tag) {
                        g_lastErrorCode = (int)fb.code;
                        g_lastErrorOp = fb.flags;
                        return -1;
                    }
                    break;
                case LUPA_FB_PHYS_MOVE:
                case LUPA_FB_PHYS_BUTTON:
                case LUPA_FB_PHYS_AXIS:
                case LUPA_FB_PHYS_KEY:
                case LUPA_FB_PHYS_FOCUS:
                    ++g_countPhys;
                    g_lastPhysKind = fb.kind;
                    g_lastPhysCode = fb.code;
                    g_lastPhysFlags = fb.flags;
                    g_lastPhysX = fb.x;
                    g_lastPhysY = fb.y;
                    g_lastPhysWindow = fb.window;
                    break;
                case LUPA_FB_USER_TOUCHED:
                    ++g_countTouched;
                    g_lastPhysKind = fb.kind;
                    g_lastPhysCode = fb.code;
                    g_lastPhysFlags = fb.flags;
                    g_lastPhysX = fb.x;
                    g_lastPhysY = fb.y;
                    g_lastPhysWindow = fb.window;
                    break;
                case LUPA_FB_CONTROL:
                    ++g_countControl;
                    g_lastControlCode = fb.code;
                    break;
                case LUPA_FB_FALLBACK:
                    ++g_countFallback;
                    break;
                case LUPA_FB_CAPTURE_META:
                    storeCaptureMeta(fb);
                    break;
                default:
                    break;
            }
        }
        uint64_t now = nowNs();
        if (now >= deadline)
            return -2;
        struct pollfd pollFd;
        pollFd.fd = fbRing->evtFd;
        pollFd.events = POLLIN;
        int timeout = (int)((deadline - now) / 1000000ULL) + 1;
        int ready = poll(&pollFd, 1, timeout);
        if (ready < 0) {
            if (errno == EINTR)
                continue;
            return -3;
        }
        if (ready == 0)
            return -2;
        uint64_t value;
        while (read(fbRing->evtFd, &value, sizeof(value)) > 0) {
        }
    }
}

static int runAckOp(struct ClientRing* cmdRing, struct ClientRing* fbRing, const char* label, uint32_t kind, uint64_t window, float x, float y, uint32_t code,
                    uint16_t flags, uint32_t reserved, const void* payload, size_t payloadLen) {
    const uint64_t tag = nowNs();
    sendOp(cmdRing, kind, window, x, y, code, flags, reserved, payload, payloadLen, tag);
    double latencyUs = 0.0;
    const int result = waitForAck(fbRing, tag, 3000, &latencyUs);
    if (result == -1) {
        printf("op %s kind=%u error=%d opkind=%u\n", label, kind, g_lastErrorCode, g_lastErrorOp);
        return -1;
    }
    if (result != 0) {
        printf("op %s kind=%u ack timeout %d\n", label, kind, result);
        return -1;
    }
    printf("op %s kind=%u ack_us=%.1f\n", label, kind, latencyUs);
    return 0;
}

static int compareU64(const void* a, const void* b) {
    uint64_t lhs = *(const uint64_t*)a;
    uint64_t rhs = *(const uint64_t*)b;
    return lhs < rhs ? -1 : lhs > rhs ? 1 : 0;
}

struct LocalPool {
    int      fd;
    uint8_t* base;
    size_t   len;
    uint32_t slotCount;
    uint32_t slotBytes;
};

static int createLocalPool(struct LocalPool* pool, uint32_t slotCount, uint32_t slotBytes) {
    memset(pool, 0, sizeof(*pool));
    pool->fd = memfd_create("lupa-media-pool", MFD_CLOEXEC);
    if (pool->fd < 0)
        return -1;
    pool->slotCount = slotCount;
    pool->slotBytes = slotBytes;
    pool->len = 4096u + (size_t)slotCount * slotBytes;
    if (ftruncate(pool->fd, (off_t)pool->len) != 0)
        return -1;
    void* raw = mmap(NULL, pool->len, PROT_READ | PROT_WRITE, MAP_SHARED, pool->fd, 0);
    if (raw == MAP_FAILED)
        return -1;
    pool->base = (uint8_t*)raw;
    uint64_t magic = LUPA_POOL_MAGIC;
    uint32_t version = LUPA_POOL_VERSION;
    uint32_t dataOffset = LUPA_POOL_DATA_OFFSET;
    uint64_t drops = 0;
    memcpy(pool->base + 0, &magic, 8);
    memcpy(pool->base + 8, &version, 4);
    memcpy(pool->base + 12, &slotCount, 4);
    memcpy(pool->base + 16, &slotBytes, 4);
    memcpy(pool->base + 20, &dataOffset, 4);
    memcpy(pool->base + 24, &drops, 8);
    memset(pool->base + LUPA_POOL_RELEASED_OFFSET, 0, (size_t)slotCount * 8);
    return 0;
}

static void releaseLocalSlot(struct LocalPool* pool, uint32_t slot, uint64_t seq) {
    if (!pool || !pool->base || slot >= pool->slotCount)
        return;
    __atomic_store_n((uint64_t*)(pool->base + LUPA_POOL_RELEASED_OFFSET + (size_t)slot * 8), seq, __ATOMIC_RELEASE);
}

struct DumpTile {
    uint32_t x, y, w, h, stream;
    uint8_t* data;
    size_t   len;
    uint32_t score;
};

struct FrameTiles {
    uint32_t frame;
    uint32_t tiles;
};

struct CaptureStats {
    int      phase;
    int      tileCount;
    int      fullCount;
    int      thumbCount;
    DumpTile dumps[2];
    DumpTile changedDump;
    uint64_t latencies[512];
    int      latCount;
    FrameTiles frames[128];
    int      frameCount;
};

static void considerDumpTile(DumpTile dumps[2], const lupa_media_desc& desc, const uint8_t* data) {
    if (desc.byte_len != desc.width * desc.height * 4)
        return;
    uint32_t score = 0;
    for (uint32_t i = 0; i < desc.width * desc.height; ++i) {
        const uint8_t* p = data + i * 4;
        if ((uint32_t)p[0] + p[1] + p[2] > 72)
            ++score;
    }
    if (dumps[0].data && dumps[1].data && score <= dumps[1].score)
        return;
    if (dumps[0].data && !dumps[1].data && score <= dumps[0].score) {
        /* keep */
    } else if (dumps[0].data && !dumps[1].data && score > dumps[0].score) {
        /* handled below */
    }
    DumpTile tile;
    memset(&tile, 0, sizeof(tile));
    tile.x = lupa_media_tile_x(&desc);
    tile.y = lupa_media_tile_y(&desc);
    tile.w = desc.width;
    tile.h = desc.height;
    tile.stream = desc.stream_id;
    tile.len = desc.byte_len;
    tile.score = score;
    tile.data = (uint8_t*)malloc(tile.len);
    if (!tile.data)
        return;
    memcpy(tile.data, data, tile.len);
    if (!dumps[0].data) {
        dumps[0] = tile;
    } else if (!dumps[1].data) {
        if (tile.score > dumps[0].score) {
            dumps[1] = dumps[0];
            dumps[0] = tile;
        } else {
            dumps[1] = tile;
        }
    } else if (tile.score > dumps[0].score) {
        free(dumps[1].data);
        dumps[1] = dumps[0];
        dumps[0] = tile;
    } else {
        free(dumps[1].data);
        dumps[1] = tile;
    }
}

static void consumeMediaDescriptors(CaptureStats* stats, struct ClientRing* mediaRing, struct LocalPool* pool) {
    lupa_media_desc desc;
    while (ringPop(mediaRing, &desc)) {
        uint8_t* data = pool->base + LUPA_POOL_DATA_OFFSET + (size_t)desc.slot * pool->slotBytes;
        const int valid = desc.slot < pool->slotCount && desc.byte_len <= pool->slotBytes;
        if (valid) {
            if ((desc.flags & LUPA_MEDIA_FLAG_THUMBNAIL) != 0) {
                ++stats->thumbCount;
            } else {
                ++stats->tileCount;
                if ((desc.flags & LUPA_MEDIA_FLAG_FULL) != 0)
                    ++stats->fullCount;
                if (stats->phase == 0) {
                    considerDumpTile(stats->dumps, desc, data);
                } else {
                    if (stats->phase == 1 && desc.byte_len == desc.width * desc.height * 4) {
                        if (stats->changedDump.data)
                            free(stats->changedDump.data);
                        stats->changedDump.x = lupa_media_tile_x(&desc);
                        stats->changedDump.y = lupa_media_tile_y(&desc);
                        stats->changedDump.w = desc.width;
                        stats->changedDump.h = desc.height;
                        stats->changedDump.stream = desc.stream_id;
                        stats->changedDump.len = desc.byte_len;
                        stats->changedDump.data = (uint8_t*)malloc(desc.byte_len);
                        if (stats->changedDump.data)
                            memcpy(stats->changedDump.data, data, desc.byte_len);
                    }
                    const uint64_t now = nowNs();
                    if (desc.pts_ns && now > desc.pts_ns && stats->latCount < 512)
                        stats->latencies[stats->latCount++] = now - desc.pts_ns;
                    int found = -1;
                    for (int i = 0; i < stats->frameCount; ++i) {
                        if (stats->frames[i].frame == desc.frames) {
                            found = i;
                            break;
                        }
                    }
                    if (found >= 0)
                        stats->frames[found].tiles++;
                    else if (stats->frameCount < 128) {
                        stats->frames[stats->frameCount].frame = desc.frames;
                        stats->frames[stats->frameCount].tiles = 1;
                        ++stats->frameCount;
                    }
                }
            }
            releaseLocalSlot(pool, desc.slot, desc.seq);
        }
    }
}

static void pumpCapture(CaptureStats* stats, struct ClientRing* fbRing, struct ClientRing* mediaRing, struct LocalPool* pool, int ms) {
    const uint64_t deadline = nowNs() + (uint64_t)ms * 1000000ULL;
    for (;;) {
        const uint64_t now = nowNs();
        if (now >= deadline)
            break;
        int remain = (int)((deadline - now) / 1000000ULL);
        if (remain > 5)
            remain = 5;
        if (remain < 1)
            remain = 1;
        struct pollfd pfds[2];
        pfds[0].fd = fbRing->evtFd;
        pfds[0].events = POLLIN;
        pfds[1].fd = mediaRing->evtFd;
        pfds[1].events = POLLIN;
        poll(pfds, 2, remain);
        if (pfds[0].revents & POLLIN) {
            uint64_t value;
            while (read(fbRing->evtFd, &value, sizeof(value)) > 0) {
            }
        }
        if (pfds[1].revents & POLLIN) {
            uint64_t value;
            while (read(mediaRing->evtFd, &value, sizeof(value)) > 0) {
            }
        }
        lupa_feedback fb;
        while (ringPop(fbRing, &fb)) {
            if (fb.kind == LUPA_FB_CAPTURE_META)
                storeCaptureMeta(fb);
            else if (fb.kind == LUPA_FB_ACK)
                ++g_countAck;
            else if (fb.kind == LUPA_FB_ERROR)
                ++g_countError;
        }
        consumeMediaDescriptors(stats, mediaRing, pool);
    }
}

static int runCaptureTest(struct ClientRing* cmdRing, struct ClientRing* fbRing, struct ClientRing* mediaRing, struct LocalPool* pool, uint64_t window,
                          float x, float y, const char* text, const char* dumpDir, int thumbWaitMs) {
    if (runAckOp(cmdRing, fbRing, "move", LUPA_OP_MOVE, window, x, y, 0, 0, 0, NULL, 0) != 0)
        return 1;
    CaptureStats stats;
    memset(&stats, 0, sizeof(stats));
    stats.phase = 0;
    pumpCapture(&stats, fbRing, mediaRing, pool, 600);
    int expectedTiles = 0;
    if (g_metaCount > 0)
        expectedTiles = (int)(g_metas[0].cols * g_metas[0].rows);
    printf("capture_initial tiles=%d full=%d thumb=%d expected=%d frames=%d\n", stats.tileCount, stats.fullCount, stats.thumbCount, expectedTiles,
           stats.frameCount);
    stats.phase = 2;
    stats.tileCount = 0;
    stats.fullCount = 0;
    stats.thumbCount = 0;
    stats.latCount = 0;
    stats.frameCount = 0;
    if (runAckOp(cmdRing, fbRing, "capture-full", LUPA_OP_CAPTURE, window, 0.0f, 0.0f, LUPA_CAPTURE_FULL, 0, 0, NULL, 0) != 0)
        return 1;
    pumpCapture(&stats, fbRing, mediaRing, pool, 300);
    uint64_t rescanP50 = 0, rescanMax = 0;
    if (stats.latCount > 0) {
        uint64_t* sorted = (uint64_t*)malloc((size_t)stats.latCount * sizeof(uint64_t));
        memcpy(sorted, stats.latencies, (size_t)stats.latCount * sizeof(uint64_t));
        qsort(sorted, (size_t)stats.latCount, sizeof(uint64_t), compareU64);
        const size_t p50 = (size_t)(((uint64_t)stats.latCount * 50 + 99) / 100 - 1);
        rescanP50 = sorted[p50 < (size_t)stats.latCount ? p50 : (size_t)stats.latCount - 1];
        rescanMax = sorted[stats.latCount - 1];
        free(sorted);
    }
    printf("capture_rescan tiles=%d full=%d expected=%d p50=%.1f max=%.1f us\n", stats.tileCount, stats.fullCount, expectedTiles,
           (double)rescanP50 / 1000.0, (double)rescanMax / 1000.0);
    stats.phase = 1;
    stats.tileCount = 0;
    stats.fullCount = 0;
    stats.thumbCount = 0;
    stats.latCount = 0;
    stats.frameCount = 0;
    const size_t textLen = strlen(text);
    for (size_t i = 0; i < textLen; ++i) {
        const uint64_t tag = nowNs();
        sendOp(cmdRing, LUPA_OP_TEXT, window, 0.0f, 0.0f, 0, 0, 1, text + i, 1, tag);
        double latencyUs = 0.0;
        if (waitForAck(fbRing, tag, 3000, &latencyUs) != 0) {
            printf("capture type char %zu failed\n", i);
            return 1;
        }
        pumpCapture(&stats, fbRing, mediaRing, pool, 120);
    }
    pumpCapture(&stats, fbRing, mediaRing, pool, 200);
    printf("capture_changed tiles=%d frames=%d thumb=%d", stats.tileCount, stats.frameCount, stats.thumbCount);
    for (int i = 0; i < stats.frameCount; ++i)
        printf(" f%u:%u", stats.frames[i].frame, stats.frames[i].tiles);
    printf("\n");
    if (thumbWaitMs > 0) {
        const int beforeThumbs = stats.thumbCount;
        pumpCapture(&stats, fbRing, mediaRing, pool, thumbWaitMs);
        printf("capture_periodic thumb=%d\n", stats.thumbCount - beforeThumbs);
    }
    if (stats.latCount > 0) {
        uint64_t* sorted = (uint64_t*)malloc((size_t)stats.latCount * sizeof(uint64_t));
        memcpy(sorted, stats.latencies, (size_t)stats.latCount * sizeof(uint64_t));
        qsort(sorted, (size_t)stats.latCount, sizeof(uint64_t), compareU64);
        const size_t p50 = (size_t)(((uint64_t)stats.latCount * 50 + 99) / 100 - 1);
        const size_t p99 = (size_t)(((uint64_t)stats.latCount * 99 + 99) / 100 - 1);
        printf("capture_latency n=%d min=%.1f p50=%.1f p99=%.1f max=%.1f us\n", stats.latCount, (double)sorted[0] / 1000.0,
               (double)sorted[p50 < (size_t)stats.latCount ? p50 : (size_t)stats.latCount - 1] / 1000.0,
               (double)sorted[p99 < (size_t)stats.latCount ? p99 : (size_t)stats.latCount - 1] / 1000.0,
               (double)sorted[stats.latCount - 1] / 1000.0);
        free(sorted);
    }
    DumpTile toDump[2];
    memset(toDump, 0, sizeof(toDump));
    toDump[0] = stats.dumps[0];
    if (stats.changedDump.data)
        toDump[1] = stats.changedDump;
    else
        toDump[1] = stats.dumps[1];
    for (int i = 0; i < 2; ++i) {
        if (!toDump[i].data)
            continue;
        char path[700];
        mkdir(dumpDir, 0755);
        snprintf(path, sizeof(path), "%s/tile_%u_%u_%u_%ux%u_%d.rgba", dumpDir, toDump[i].stream, toDump[i].x, toDump[i].y, toDump[i].w, toDump[i].h, i);
        FILE* f = fopen(path, "wb");
        if (f) {
            fwrite(toDump[i].data, 1, toDump[i].len, f);
            fclose(f);
            printf("capture_dump path=%s stream=%u x=%u y=%u w=%u h=%u\n", path, toDump[i].stream, toDump[i].x, toDump[i].y, toDump[i].w,
                   toDump[i].h);
        }
        free(toDump[i].data);
    }
    return stats.tileCount > 0 && expectedTiles > 0 ? 0 : 1;
}

int main(int argc, char** argv) {
    const char* socketPath = NULL;
    int         haveWindow = 0;
    uint64_t    window = 0;
    float       x = 0.0f;
    float       y = 0.0f;
    int         haveCoords = 0;
    int         bench = 0;
    int         listenMs = 0;
    int         holdKey = -1;
    const char* captureDir = NULL;
    int         thumbWaitMs = 0;
    const char* text = "hello";
    uint16_t    color = 1;
    for (int i = 1; i < argc; ++i) {
        if (strcmp(argv[i], "--socket") == 0 && i + 1 < argc)
            socketPath = argv[++i];
        else if (strcmp(argv[i], "--window") == 0 && i + 1 < argc) {
            window = strtoull(argv[++i], NULL, 0);
            haveWindow = 1;
        } else if (strcmp(argv[i], "--x") == 0 && i + 1 < argc) {
            x = strtof(argv[++i], NULL);
            haveCoords |= 1;
        } else if (strcmp(argv[i], "--y") == 0 && i + 1 < argc) {
            y = strtof(argv[++i], NULL);
            haveCoords |= 2;
        } else if (strcmp(argv[i], "--agent") == 0 && i + 1 < argc)
            g_agent = (uint16_t)strtoul(argv[++i], NULL, 0);
        else if (strcmp(argv[i], "--color") == 0 && i + 1 < argc)
            color = (uint16_t)strtoul(argv[++i], NULL, 0);
        else if (strcmp(argv[i], "--bench") == 0 && i + 1 < argc)
            bench = atoi(argv[++i]);
        else if (strcmp(argv[i], "--listen") == 0 && i + 1 < argc)
            listenMs = atoi(argv[++i]);
        else if (strcmp(argv[i], "--hold-key") == 0 && i + 1 < argc)
            holdKey = atoi(argv[++i]);
        else if (strcmp(argv[i], "--capture") == 0 && i + 1 < argc)
            captureDir = argv[++i];
        else if (strcmp(argv[i], "--thumb-wait") == 0 && i + 1 < argc)
            thumbWaitMs = atoi(argv[++i]);
        else if (strcmp(argv[i], "--text") == 0 && i + 1 < argc)
            text = argv[++i];
        else {
            fprintf(stderr, "usage: lupa-test [--socket path] --window addr --x X --y Y [--agent N] [--color N] [--text STR] [--bench N] [--listen MS] [--hold-key EVDEV] [--capture DIR]\n");
            return 1;
        }
    }
    if (!haveWindow || haveCoords != 3) {
        fprintf(stderr, "lupa-test: --window, --x and --y are required\n");
        return 1;
    }

    struct ClientRing cmdRing;
    struct ClientRing fbRing;
    struct ClientRing mediaRing;
    struct LocalPool pool;
    memset(&mediaRing, 0, sizeof(mediaRing));
    memset(&pool, 0, sizeof(pool));
    if (createRing(1024, &cmdRing, 1) != 0 || createRing(4096, &fbRing, 0) != 0)
        die("ring");
    int captureMode = captureDir != NULL;
    if (captureMode) {
        if (createLocalPool(&pool, 32, LUPA_CAPTURE_POOL_SLOT_BYTES) != 0 || createRing(1024, &mediaRing, 0) != 0)
            die("capture pool");
    }
    const int sock = connectSocket(socketPath);

    lupa_hello hello;
    memset(&hello, 0, sizeof(hello));
    hello.magic = LUPA_SOCK_MAGIC;
    hello.version = LUPA_SOCK_VERSION;
    hello.agent = g_agent;
    hello.color = color;
    hello.reserved = captureMode ? LUPA_HELLO_FLAG_CAPTURE : 0;

    int fds[7] = {cmdRing.shmFd, cmdRing.evtFd, fbRing.shmFd, fbRing.evtFd, -1, -1, -1};
    int fdCount = 4;
    if (captureMode) {
        fds[4] = pool.fd;
        fds[5] = mediaRing.shmFd;
        fds[6] = mediaRing.evtFd;
        fdCount = 7;
    }
    char control[CMSG_SPACE(7 * sizeof(int))];
    memset(control, 0, sizeof(control));
    struct msghdr msg;
    memset(&msg, 0, sizeof(msg));
    struct iovec iov;
    iov.iov_base = &hello;
    iov.iov_len = sizeof(hello);
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control;
    msg.msg_controllen = CMSG_SPACE(fdCount * sizeof(int));
    struct cmsghdr* cmsg = CMSG_FIRSTHDR(&msg);
    cmsg->cmsg_level = SOL_SOCKET;
    cmsg->cmsg_type = SCM_RIGHTS;
    cmsg->cmsg_len = CMSG_LEN(fdCount * sizeof(int));
    memcpy(CMSG_DATA(cmsg), fds, (size_t)fdCount * sizeof(int));
    if (sendmsg(sock, &msg, 0) != (ssize_t)sizeof(hello))
        die("send hello");

    struct pollfd helloPoll;
    helloPoll.fd = sock;
    helloPoll.events = POLLIN;
    if (poll(&helloPoll, 1, 3000) <= 0) {
        fprintf(stderr, "lupa-test: hello ack timeout\n");
        return 1;
    }
    lupa_hello_ack ack;
    if (recv(sock, &ack, sizeof(ack), MSG_DONTWAIT) != (ssize_t)sizeof(ack)) {
        fprintf(stderr, "lupa-test: bad hello ack\n");
        return 1;
    }
    if (ack.magic != LUPA_SOCK_MAGIC || ack.version != LUPA_SOCK_VERSION || ack.ok != 1) {
        fprintf(stderr, "lupa-test: hello rejected ok=%u\n", ack.ok);
        return 1;
    }
    printf("connected agent=%u window=0x%llx center=%.1f,%.1f\n", (unsigned)g_agent, (unsigned long long)window, x, y);

    int failures = 0;
    if (captureMode) {
        const int result = runCaptureTest(&cmdRing, &fbRing, &mediaRing, &pool, window, x, y, text, captureDir, thumbWaitMs);
        close(sock);
        return result;
    }
    if (listenMs > 0) {
        const uint64_t tag = nowNs();
        sendOp(&cmdRing, LUPA_OP_MOVE, window, x, y, 0, 0, 0, NULL, 0, tag);
        double latencyUs = 0.0;
        if (waitForAck(&fbRing, tag, 3000, &latencyUs) != 0) {
            fprintf(stderr, "lupa-test: listen move failed\n");
            return 1;
        }
        if (holdKey >= 0) {
            const uint64_t keyTag = nowNs();
            sendOp(&cmdRing, LUPA_OP_KEY_DOWN, window, 0.0f, 0.0f, (uint32_t)holdKey, 0, 0, NULL, 0, keyTag);
            if (waitForAck(&fbRing, keyTag, 3000, &latencyUs) != 0) {
                fprintf(stderr, "lupa-test: listen hold key failed\n");
                return 1;
            }
            printf("held key=%d\n", holdKey);
        }
        const uint64_t deadline = nowNs() + (uint64_t)listenMs * 1000000ULL;
        while (nowNs() < deadline) {
            struct pollfd pollFd;
            pollFd.fd = fbRing.evtFd;
            pollFd.events = POLLIN;
            int ready = poll(&pollFd, 1, 50);
            if (ready > 0) {
                uint64_t value;
                while (read(fbRing.evtFd, &value, sizeof(value)) > 0) {
                }
            }
            lupa_feedback fb;
            while (ringPop(&fbRing, &fb)) {
                if (fb.kind == LUPA_FB_ACK) {
                    ++g_countAck;
                } else if (fb.kind == LUPA_FB_ERROR) {
                    ++g_countError;
                } else if (fb.kind == LUPA_FB_USER_TOUCHED) {
                    ++g_countTouched;
                    g_lastPhysKind = fb.kind;
                    g_lastPhysCode = fb.code;
                    g_lastPhysFlags = fb.flags;
                    g_lastPhysX = fb.x;
                    g_lastPhysY = fb.y;
                    g_lastPhysWindow = fb.window;
                    printf("touched agent=%u window=0x%llx x=%.1f y=%.1f\n", (unsigned)fb.agent, (unsigned long long)fb.window, fb.x, fb.y);
                } else if (fb.kind == LUPA_FB_CONTROL) {
                    ++g_countControl;
                    g_lastControlCode = fb.code;
                    printf("control agent=%u window=0x%llx code=%u\n", (unsigned)fb.agent, (unsigned long long)fb.window, fb.code);
                } else if (fb.kind == LUPA_FB_FALLBACK) {
                    ++g_countFallback;
                    printf("fallback agent=%u window=0x%llx code=%u opkind=%u\n", (unsigned)fb.agent, (unsigned long long)fb.window, fb.code,
                           fb.flags);
                } else {
                    ++g_countPhys;
                    g_lastPhysKind = fb.kind;
                    g_lastPhysCode = fb.code;
                    g_lastPhysFlags = fb.flags;
                    g_lastPhysX = fb.x;
                    g_lastPhysY = fb.y;
                    g_lastPhysWindow = fb.window;
                    printf("phys kind=%u agent=%u flags=%u x=%.1f y=%.1f code=%u window=0x%llx\n", fb.kind, (unsigned)fb.agent, (unsigned)fb.flags, fb.x,
                           fb.y, fb.code, (unsigned long long)fb.window);
                }
            }
        }
        printf("listen phys=%llu touched=%llu lastkind=%llu lastcode=%u lastflags=%u lastx=%.1f lasty=%.1f lastwin=0x%llx control=%llu lastcontrol=%u\n",
               (unsigned long long)g_countPhys, (unsigned long long)g_countTouched, (unsigned long long)g_lastPhysKind, g_lastPhysCode,
               (unsigned)g_lastPhysFlags, g_lastPhysX, g_lastPhysY, (unsigned long long)g_lastPhysWindow, (unsigned long long)g_countControl,
               g_lastControlCode);
    } else if (bench > 0) {
        uint64_t* samples = (uint64_t*)malloc((size_t)bench * sizeof(uint64_t));
        if (!samples)
            die("malloc");
        for (int i = 0; i < bench; ++i) {
            const uint64_t tag = nowNs();
            sendOp(&cmdRing, LUPA_OP_MOVE, window, x, y, 0, 0, 0, NULL, 0, tag);
            double latencyUs = 0.0;
            const int result = waitForAck(&fbRing, tag, 3000, &latencyUs);
            if (result != 0) {
                printf("bench op %d failed result=%d error=%d\n", i, result, g_lastErrorCode);
                failures = 1;
                break;
            }
            samples[i] = (uint64_t)(latencyUs * 1000.0);
        }
        if (!failures) {
            uint64_t* sorted = (uint64_t*)malloc((size_t)bench * sizeof(uint64_t));
            memcpy(sorted, samples, (size_t)bench * sizeof(uint64_t));
            qsort(sorted, (size_t)bench, sizeof(uint64_t), compareU64);
            const size_t p50Index = (size_t)(((uint64_t)bench * 50 + 99) / 100 - 1);
            const size_t p99Index = (size_t)(((uint64_t)bench * 99 + 99) / 100 - 1);
            printf("bench n=%d min=%.1f p50=%.1f p99=%.1f max=%.1f us\n", bench, (double)sorted[0] / 1000.0,
                   (double)sorted[p50Index < (size_t)bench ? p50Index : (size_t)bench - 1] / 1000.0,
                   (double)sorted[p99Index < (size_t)bench ? p99Index : (size_t)bench - 1] / 1000.0,
                   (double)sorted[(size_t)bench - 1] / 1000.0);
            free(sorted);
        }
        free(samples);
    } else {
        failures |= runAckOp(&cmdRing, &fbRing, "move", LUPA_OP_MOVE, window, x, y, 0, 0, 0, NULL, 0) != 0;
        failures |= runAckOp(&cmdRing, &fbRing, "down", LUPA_OP_BUTTON_DOWN, window, x, y, 0x110, 0, 0, NULL, 0) != 0;
        failures |= runAckOp(&cmdRing, &fbRing, "up", LUPA_OP_BUTTON_UP, window, x, y, 0x110, 0, 0, NULL, 0) != 0;
        const size_t textLen = strlen(text) > 24 ? 24 : strlen(text);
        failures |= runAckOp(&cmdRing, &fbRing, "text", LUPA_OP_TEXT, window, 0.0f, 0.0f, 0, 0, (uint32_t)textLen, text, textLen) != 0;
        failures |= runAckOp(&cmdRing, &fbRing, "barrier", LUPA_OP_BARRIER, window, 0.0f, 0.0f, 0, 0, 0, NULL, 0) != 0;
    }
    printf("feedback ack=%llu error=%llu phys=%llu touched=%llu control=%llu fallback=%llu\n", (unsigned long long)g_countAck,
           (unsigned long long)g_countError, (unsigned long long)g_countPhys, (unsigned long long)g_countTouched, (unsigned long long)g_countControl,
           (unsigned long long)g_countFallback);
    close(sock);
    return failures ? 1 : 0;
}
