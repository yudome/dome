#define WLR_USE_UNSTABLE

#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/managers/eventLoop/EventLoopManager.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/devices/IKeyboard.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/Compositor.hpp>
#include <hyprland/src/config/values/types/FloatValue.hpp>
#include <hyprland/src/config/values/types/IntValue.hpp>
#include <hyprland/src/render/GLRenderer.hpp>
#include <hyprland/src/render/OpenGL.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/gl/GLFramebuffer.hpp>
#include <hyprland/src/render/pass/ClearPassElement.hpp>
#include <hyprland/src/render/types.hpp>
#include <hyprland/src/desktop/state/FocusState.hpp>
#include <hyprland/src/desktop/state/WindowState.hpp>
#include <hyprland/src/desktop/view/WLSurface.hpp>
#include <hyprland/src/desktop/view/View.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowPresentation.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <hyprland/src/protocols/core/DataDevice.hpp>
#include <hyprland/src/protocols/core/Seat.hpp>
#include <hyprland/src/protocols/XDGShell.hpp>
#include <hyprland/src/helpers/math/Math.hpp>
#include <hyprland/src/helpers/signal/Signal.hpp>
#include <hyprland/protocols/wayland.hpp>
#include <wayland-server-core.h>
#include <wayland-server-protocol.h>
#include <wayland-util.h>

#include <hyprutils/memory/Casts.hpp>
#include <hyprutils/os/FileDescriptor.hpp>

#include <xkbcommon/xkbcommon.h>

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dirent.h>
#include <fcntl.h>
#include <functional>
#include <memory>
#include <set>
#include <string>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#include <unordered_map>
#include <vector>

#include "../core/include/lupa_proto.h"
#include "lupa_feedback.h"

using namespace Hyprutils::Math;
using namespace Hyprutils::Memory;
using Hyprutils::OS::CFileDescriptor;

static HANDLE g_handle = nullptr;

static constexpr uint64_t RING_MAGIC = 0x6c7570612d72696eULL;
static constexpr uint32_t RING_VERSION = 1;

struct alignas(64) CachePaddedU64 {
    std::atomic<uint64_t> v{0};
};

struct RingHeader {
    uint64_t      magic;
    uint32_t      version;
    uint32_t      elem_size;
    uint32_t      capacity;
    uint32_t      reserved;
    CachePaddedU64 head;
    CachePaddedU64 tail;
};

static_assert(sizeof(RingHeader) == 192);
static_assert(offsetof(RingHeader, head) == 64);
static_assert(offsetof(RingHeader, tail) == 128);

static uint64_t nowNs() {
    timespec ts{};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}

static uint32_t nowMs() {
    return static_cast<uint32_t>(nowNs() / 1000000ULL);
}

static std::string runtimeDir() {
    const char* runtime = getenv("XDG_RUNTIME_DIR");
    if (!runtime || !*runtime)
        return "/tmp";
    return runtime;
}

static std::string instanceDir() {
    const std::string hyprDir = runtimeDir() + "/hypr";
    DIR* fdDir = opendir("/proc/self/fd");
    if (!fdDir)
        return hyprDir;
    dirent* entry = nullptr;
    std::string found;
    while ((entry = readdir(fdDir)) != nullptr) {
        const std::string name = entry->d_name;
        if (name == "." || name == "..")
            continue;
        char link[512];
        const ssize_t count = readlink(("/proc/self/fd/" + name).c_str(), link, sizeof(link) - 1);
        if (count <= 0)
            continue;
        link[count] = '\0';
        const std::string target = link;
        const size_t marker = target.find("/hypr/");
        if (marker == std::string::npos)
            continue;
        const size_t end = target.find('/', marker + 6);
        if (end == std::string::npos)
            continue;
        const std::string candidate = target.substr(0, end);
        struct stat st;
        if (stat((candidate + "/.socket2.sock").c_str(), &st) != 0)
            continue;
        found = candidate;
        break;
    }
    closedir(fdDir);
    return found.empty() ? hyprDir : found;
}

struct MappedRing {
    int         fd = -1;
    uint8_t*    base = nullptr;
    RingHeader* hdr = nullptr;
    size_t      len = 0;
    uint32_t    cap = 0;
    uint64_t    pos = 0;
};

static bool mapRing(int fd, bool producer, MappedRing& out) {
    struct stat st;
    if (fstat(fd, &st) != 0 || st.st_size < static_cast<off_t>(sizeof(RingHeader)))
        return false;
    if (st.st_size > static_cast<off_t>(64 * 1024 * 1024))
        return false;
    const size_t len = static_cast<size_t>(st.st_size);
    void* raw = mmap(nullptr, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (raw == MAP_FAILED)
        return false;
    auto* hdr = reinterpret_cast<RingHeader*>(raw);
    const uint32_t cap = hdr->capacity;
    const bool valid = hdr->magic == RING_MAGIC && hdr->version == RING_VERSION && hdr->elem_size == 64 && cap > 0 && (cap & (cap - 1)) == 0 && cap <= (1u << 20) &&
                       static_cast<size_t>(sizeof(RingHeader)) + static_cast<size_t>(cap) * 64 == len;
    if (!valid) {
        munmap(raw, len);
        return false;
    }
    out.fd = fd;
    out.base = static_cast<uint8_t*>(raw);
    out.hdr = hdr;
    out.len = len;
    out.cap = cap;
    out.pos = producer ? hdr->head.v.load(std::memory_order_acquire) : hdr->tail.v.load(std::memory_order_acquire);
    return true;
}

static void unmapRing(MappedRing& ring) {
    if (ring.base) {
        munmap(ring.base, ring.len);
        ring.base = nullptr;
        ring.hdr = nullptr;
    }
    if (ring.fd >= 0) {
        close(ring.fd);
        ring.fd = -1;
    }
}

static bool ringPush(MappedRing& ring, int eventFd, const void* record) {
    const uint64_t tail = ring.hdr->tail.v.load(std::memory_order_acquire);
    if (ring.pos - tail >= ring.cap)
        return false;
    const uint64_t index = ring.pos & (static_cast<uint64_t>(ring.cap) - 1);
    memcpy(ring.base + sizeof(RingHeader) + index * 64, record, 64);
    ring.hdr->head.v.store(ring.pos + 1, std::memory_order_release);
    ++ring.pos;
    const uint64_t one = 1;
    const ssize_t ignored = write(eventFd, &one, sizeof(one));
    (void)ignored;
    return true;
}

static bool ringPop(MappedRing& ring, void* record) {
    const uint64_t head = ring.hdr->head.v.load(std::memory_order_acquire);
    if (head == ring.pos)
        return false;
    const uint64_t index = ring.pos & (static_cast<uint64_t>(ring.cap) - 1);
    memcpy(record, ring.base + sizeof(RingHeader) + index * 64, 64);
    ring.hdr->tail.v.store(ring.pos + 1, std::memory_order_release);
    ++ring.pos;
    return true;
}

static uint64_t windowAddress(const PHLWINDOW& window) {
    return static_cast<uint64_t>(reinterpret_cast<uintptr_t>(window.get()));
}

static PHLWINDOW findWindow(uint64_t address) {
    if (!address)
        return {};
    for (const auto& window : Desktop::windowState()->windows()) {
        if (!window || !window->mapped() || window->isHidden())
            continue;
        if (windowAddress(window) == address)
            return window;
    }
    return {};
}

struct CapturePool {
    int        fd = -1;
    uint8_t*   base = nullptr;
    size_t     len = 0;
    uint32_t   slotCount = 0;
    uint32_t   slotBytes = 0;
    uint64_t   used[LUPA_POOL_MAX_SLOTS]{};
    uint32_t   next = 0;
};

static bool mapPool(int fd, CapturePool& out) {
    struct stat st;
    if (fstat(fd, &st) != 0 || st.st_size < static_cast<off_t>(LUPA_POOL_DATA_OFFSET))
        return false;
    if (st.st_size > static_cast<off_t>(512 * 1024 * 1024))
        return false;
    const size_t len = static_cast<size_t>(st.st_size);
    void* raw = mmap(nullptr, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (raw == MAP_FAILED)
        return false;
    auto* base = static_cast<uint8_t*>(raw);
    uint64_t magic = 0;
    uint32_t version = 0;
    uint32_t slotCount = 0;
    uint32_t slotBytes = 0;
    uint32_t dataOffset = 0;
    memcpy(&magic, base, 8);
    memcpy(&version, base + 8, 4);
    memcpy(&slotCount, base + 12, 4);
    memcpy(&slotBytes, base + 16, 4);
    memcpy(&dataOffset, base + 20, 4);
    const uint64_t expected = static_cast<uint64_t>(LUPA_POOL_DATA_OFFSET) + static_cast<uint64_t>(slotCount) * slotBytes;
    const bool valid = magic == LUPA_POOL_MAGIC && version == LUPA_POOL_VERSION && slotCount > 0 && slotCount <= LUPA_POOL_MAX_SLOTS && slotBytes > 0 &&
                       dataOffset == LUPA_POOL_DATA_OFFSET && static_cast<uint64_t>(LUPA_POOL_RELEASED_OFFSET) + static_cast<uint64_t>(slotCount) * 8 <= dataOffset &&
                       expected == len;
    if (!valid) {
        munmap(raw, len);
        return false;
    }
    out.fd = fd;
    out.base = base;
    out.len = len;
    out.slotCount = slotCount;
    out.slotBytes = slotBytes;
    memset(out.used, 0, sizeof(out.used));
    out.next = 0;
    return true;
}

static void unmapPool(CapturePool& pool) {
    if (pool.base) {
        munmap(pool.base, pool.len);
        pool.base = nullptr;
    }
    if (pool.fd >= 0) {
        close(pool.fd);
        pool.fd = -1;
    }
    pool.len = 0;
    pool.slotCount = 0;
    pool.slotBytes = 0;
    pool.next = 0;
}

static int poolAlloc(CapturePool& pool, uint64_t seq) {
    if (!pool.base || seq == 0)
        return -1;
    for (uint32_t offset = 0; offset < pool.slotCount; ++offset) {
        const uint32_t slot = (pool.next + offset) % pool.slotCount;
        auto* releasedPtr = reinterpret_cast<uint64_t*>(pool.base + LUPA_POOL_RELEASED_OFFSET + static_cast<size_t>(slot) * 8);
        if (__atomic_load_n(releasedPtr, __ATOMIC_ACQUIRE) == pool.used[slot]) {
            pool.used[slot] = seq;
            pool.next = (slot + 1) % pool.slotCount;
            return static_cast<int>(slot);
        }
    }
    __atomic_fetch_add(reinterpret_cast<uint64_t*>(pool.base + 24), 1, __ATOMIC_RELAXED);
    return -1;
}

static uint8_t* poolSlotPtr(CapturePool& pool, uint32_t slot) {
    return pool.base + LUPA_POOL_DATA_OFFSET + static_cast<size_t>(slot) * pool.slotBytes;
}

static void poolCancel(CapturePool& pool, uint32_t slot, uint64_t seq) {
    if (!pool.base || slot >= pool.slotCount || pool.used[slot] != seq)
        return;
    auto* releasedPtr = reinterpret_cast<uint64_t*>(pool.base + LUPA_POOL_RELEASED_OFFSET + static_cast<size_t>(slot) * 8);
    pool.used[slot] = __atomic_load_n(releasedPtr, __ATOMIC_ACQUIRE);
}

struct CaptureTarget {
    uint64_t               windowAddr = 0;
    uint32_t               streamId = 0;
    PHLWINDOWREF           window;
    WP<CWLSurfaceResource> surface;
    CHyprSignalListener    commitListener;
    SP<Render::IFramebuffer> sourceFB;
    SP<Render::IFramebuffer> captureFB;
    SP<Render::IFramebuffer> thumbFB;
    int                    srcW = 0, srcH = 0, capW = 0, capH = 0, thumbW = 0, thumbH = 0;
    int                    cols = 0, rows = 0;
    std::vector<uint8_t>   dirtyTiles;
    bool                   needsFull = true;
    bool                   pendingCapture = false;
    bool                   pendingThumb = false;
    bool                   thumbDue = true;
    bool                   commitPending = false;
    bool                   commitHasDamage = false;
    CRegion                commitDamage;
    bool                   dead = false;
    uint64_t               lastCommitNs = 0;
    uint64_t               pendingPtsNs = 0;
    uint64_t               nextThumbNs = 0;
    uint32_t               frameSeq = 0;
    int                    metaCapW = 0, metaCapH = 0, metaCols = 0, metaRows = 0;
};

struct AgentState {
    uint16_t                 id = 0;
    uint16_t                 color = 0;
    int                      seatIndex = 0;
    xkb_state*               xkbState = nullptr;
    uint64_t                 xkbGen = 0;
    int                      sockFd = -1;
    int                      cmdEvtFd = -1;
    int                      fbEvtFd = -1;
    MappedRing               cmdRing;
    MappedRing               fbRing;
    wl_event_source*         sockSource = nullptr;
    wl_event_source*         cmdSource = nullptr;
    bool                     capture = false;
    MappedRing               mediaRing;
    CapturePool              pool;
    int                      mediaEvtFd = -1;
    uint32_t                 nextStreamId = 1;
    std::unordered_map<uint64_t, std::unique_ptr<CaptureTarget>> captureTargets;
    bool                     dead = false;
    PHLWINDOWREF             targetWindow;
    uint64_t                 targetAddr = 0;
    Vector2D                 cursor{0.0, 0.0};
    std::set<uint32_t>       buttonsDown;
    std::set<uint32_t>       keysDown;
    std::set<uint32_t>       heldMods;
    uint32_t                 modsDepressed = 0;
    bool                     pointerInside = false;
    WP<CWLSurfaceResource>   fallbackPointerSurface;
    WP<CWLSurfaceResource>   fallbackKeyboardSurface;
    std::weak_ptr<AgentState> self;
    std::string              pasteBuffer;
};

static std::vector<std::shared_ptr<AgentState>> g_agents;
static wl_event_source* g_listenSource = nullptr;
static int g_listenFd = -1;
static int g_fifoFd = -1;
static int64_t g_lastFifoOpen = 0;
static CHyprSignalListener g_tickListener;
static CHyprSignalListener g_moveListener;
static CHyprSignalListener g_buttonListener;
static CHyprSignalListener g_axisListener;
static CHyprSignalListener g_keyListener;
static CHyprSignalListener g_focusListener;
static CHyprSignalListener g_closeListener;
static CHyprSignalListener g_destroyListener;
static CHyprSignalListener g_exitListener;
static CFunctionHook* g_grabHook = nullptr;
static CFunctionHook* g_dragHook = nullptr;

struct CaptureJob {
    uint64_t window = 0;
    uint32_t streamId = 0;
    uint64_t ptsNs = 0;
    uint32_t frameSeq = 0;
    uint32_t slot = 0;
    uint64_t seq = 0;
    uint32_t tileX = 0, tileY = 0, width = 0, height = 0;
    uint32_t flags = 0;
    uint32_t pboOffset = 0;
    uint32_t byteLen = 0;
};

struct PendingCaptureBatch {
    GLuint                       pbo = 0;
    GLsync                       sync = nullptr;
    size_t                       bytes = 0;
    std::vector<CaptureJob>      jobs;
    std::weak_ptr<AgentState>    agent;
    wl_event_source*             timer = nullptr;
    int                          attempts = 0;
};

static std::vector<std::shared_ptr<PendingCaptureBatch>> g_pendingCaptures;
static CHyprSignalListener g_renderStageListener;
static wl_event_source* g_thumbTimer = nullptr;
static int g_thumbIntervalMs = LUPA_THUMBNAIL_MS_DEFAULT;
static float g_captureScale = LUPA_CAPTURE_SCALE_DEFAULT;
static int g_captureTargetCount = 0;
static bool g_capturing = false;
static bool g_captureFlushScheduled = false;
static uint64_t g_captureSeq = 0;

static bool userHolds(const SP<CWLSurfaceResource>& surface) {
    if (!surface)
        return false;
    wl_client* client = surface->client();
    auto keyboard = g_pSeatManager ? g_pSeatManager->m_state.keyboardFocus.lock() : SP<CWLSurfaceResource>{};
    auto pointer = g_pSeatManager ? g_pSeatManager->m_state.pointerFocus.lock() : SP<CWLSurfaceResource>{};
    wl_client* keyboardClient = keyboard ? keyboard->client() : nullptr;
    wl_client* pointerClient = pointer ? pointer->client() : nullptr;
    if (!keyboardClient && !pointerClient)
        return true;
    return client && (client == keyboardClient || client == pointerClient);
}

using AddOrStartGrabFn = void (*)(CXDGShellProtocol*, SP<CXDGPopupResource>);
using InitiateDragFn = void (*)(CWLDataDeviceProtocol*, WP<CWLDataSourceResource>, SP<CWLSurfaceResource>, SP<CWLSurfaceResource>);

static void guardedAddOrStartGrab(CXDGShellProtocol* protocol, SP<CXDGPopupResource> popup) {
    auto xdg = popup ? popup->m_surface.lock() : SP<CXDGSurfaceResource>{};
    auto surface = xdg ? xdg->m_surface.lock() : SP<CWLSurfaceResource>{};
    if (!userHolds(surface))
        return;
    if (g_grabHook && g_grabHook->m_original)
        reinterpret_cast<AddOrStartGrabFn>(g_grabHook->m_original)(protocol, popup);
}

static void guardedInitiateDrag(CWLDataDeviceProtocol* protocol, WP<CWLDataSourceResource> source, SP<CWLSurfaceResource> icon, SP<CWLSurfaceResource> origin) {
    if (!userHolds(origin)) {
        auto live = source.lock();
        if (live)
            live->cancelled();
        return;
    }
    if (g_dragHook && g_dragHook->m_original)
        reinterpret_cast<InitiateDragFn>(g_dragHook->m_original)(protocol, source, icon, origin);
}

static CFunctionHook* installHook(const std::string& symbol, void* replacement) {
    auto matches = HyprlandAPI::findFunctionsByName(g_handle, symbol);
    if (matches.size() != 1)
        return nullptr;
    auto* hook = HyprlandAPI::createFunctionHook(g_handle, matches.front().address, replacement);
    if (!hook)
        return nullptr;
    if (!hook->hook()) {
        HyprlandAPI::removeFunctionHook(g_handle, hook);
        return nullptr;
    }
    return hook;
}

static std::string fifoPath() {
    return instanceDir() + "/agent-cursor.fifo";
}

static void openFifo() {
    if (g_fifoFd >= 0)
        return;
    const int64_t now = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
    if (now - g_lastFifoOpen < 500)
        return;
    g_lastFifoOpen = now;
    const auto path = fifoPath();
    struct stat st;
    if (stat(path.c_str(), &st) != 0)
        mkfifo(path.c_str(), 0600);
    g_fifoFd = open(path.c_str(), O_WRONLY | O_NONBLOCK);
    if (g_fifoFd < 0)
        g_fifoFd = -1;
}

static void closeFifo() {
    if (g_fifoFd < 0)
        return;
    close(g_fifoFd);
    g_fifoFd = -1;
}

static void writePosition(double x, double y) {
    if (g_fifoFd < 0)
        openFifo();
    if (g_fifoFd < 0)
        return;
    char buffer[64];
    const int len = snprintf(buffer, sizeof(buffer), "%.0f %.0f\n", x, y);
    if (len <= 0)
        return;
    const ssize_t written = write(g_fifoFd, buffer, static_cast<size_t>(len));
    if (written < 0) {
        if (errno == EAGAIN)
            return;
        closeFifo();
    }
}

static void emitFeedback(AgentState& agent, lupa_feedback rec) {
    if (agent.dead || !agent.fbRing.base)
        return;
    rec.agent = agent.id;
    ringPush(agent.fbRing, agent.fbEvtFd, &rec);
}

static void broadcastFeedback(lupa_feedback rec) {
    for (auto& agent : g_agents) {
        if (agent && !agent->dead)
            emitFeedback(*agent, rec);
    }
}

static void emitSimple(AgentState& agent, uint32_t kind, uint64_t window, uint64_t opTs, uint32_t code, uint32_t flags, float x, float y) {
    lupa_feedback rec{};
    rec.kind = kind;
    rec.flags = static_cast<uint16_t>(flags);
    rec.window = window;
    rec.timestamp_ns = nowNs();
    rec.op_timestamp_ns = opTs;
    rec.x = x;
    rec.y = y;
    rec.code = code;
    emitFeedback(agent, rec);
}

static void emitError(AgentState& agent, uint64_t window, uint64_t opTs, uint32_t error, uint32_t opKind) {
    emitSimple(agent, LUPA_FB_ERROR, window, opTs, error, opKind, 0.0f, 0.0f);
}

static void updateCaptureInfrastructure();
static void scheduleCaptureFlush();
static void onCaptureReadTimerBatch(const std::shared_ptr<PendingCaptureBatch>& batch);

class RendererAccess : public Render::IHyprRenderer {
  public:
    using Render::IHyprRenderer::renderWindow;
};

static bool renderWindowToFB(const PHLWINDOW& window, const PHLMONITOR& monitor, const SP<Render::IFramebuffer>& fb, int width, int height) {
    CRegion damage = {0.0, 0.0, static_cast<double>(width), static_cast<double>(height)};
    if (!g_pHyprRenderer || !g_pHyprRenderer->beginFullFakeRender(monitor, damage, fb))
        return false;
    bool finishing = false;
    const Render::CScopeGuard cleanup([&]() {
        if (!finishing)
            g_pHyprRenderer->abortRender();
    });
    auto& ctx = g_pHyprRenderer->context();
    ctx.m_data.fbSize = Vector2D{width, height};
    g_pHyprRenderer->setProjectionType(ctx, Render::RPT_EXPORT);
    ctx.m_data.transformDamage = false;
    g_pHyprRenderer->setViewport(0, 0, width, height);
    ctx.m_data.blockScreenShader = true;
    ctx.m_renderingSnapshot = true;
    ctx.m_blockSurfaceFeedback = true;
    g_pHyprRenderer->draw(ctx, CClearPassElement::SClearData{{0.0F, 0.0F, 0.0F, 1.0F}}, damage);
    auto* access = static_cast<RendererAccess*>(g_pHyprRenderer.get());
    access->renderWindow(ctx, window, monitor, window->presentation().renderPresentation(nullptr), Time::steadyNow(), false, Render::RENDER_PASS_ALL, true, true);
    finishing = true;
    g_pHyprRenderer->endRender();
    return true;
}

static void emitCaptureMeta(AgentState& agent, CaptureTarget& target) {
    lupa_feedback rec{};
    rec.kind = LUPA_FB_CAPTURE_META;
    rec.window = target.windowAddr;
    rec.timestamp_ns = nowNs();
    rec.x = g_captureScale;
    rec.y = static_cast<float>(LUPA_TILE_SIZE);
    rec.code = target.streamId;
    uint32_t vals[4] = {static_cast<uint32_t>(target.capW), static_cast<uint32_t>(target.capH), static_cast<uint32_t>(target.cols),
                        static_cast<uint32_t>(target.rows)};
    memcpy(rec.payload, vals, sizeof(vals));
    emitFeedback(agent, rec);
    target.metaCapW = target.capW;
    target.metaCapH = target.capH;
    target.metaCols = target.cols;
    target.metaRows = target.rows;
}

static bool updateTargetGeometry(AgentState& agent, CaptureTarget& target, PHLWINDOW window, PHLMONITOR monitor) {
    if (!window || !monitor)
        return false;
    const Vector2D size = window->size(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
    const int srcW = std::max(1, static_cast<int>(std::lround(size.x * monitor->m_scale)));
    const int srcH = std::max(1, static_cast<int>(std::lround(size.y * monitor->m_scale)));
    const float scale = std::clamp(g_captureScale, 0.1f, 1.0f);
    const int capW = std::max(1, static_cast<int>(std::lround(srcW * scale)));
    const int capH = std::max(1, static_cast<int>(std::lround(srcH * scale)));
    if (srcW == target.srcW && srcH == target.srcH && capW == target.capW && capH == target.capH && target.cols > 0)
        return false;
    target.srcW = srcW;
    target.srcH = srcH;
    target.capW = capW;
    target.capH = capH;
    target.cols = (capW + static_cast<int>(LUPA_TILE_SIZE) - 1) / static_cast<int>(LUPA_TILE_SIZE);
    target.rows = (capH + static_cast<int>(LUPA_TILE_SIZE) - 1) / static_cast<int>(LUPA_TILE_SIZE);
    target.dirtyTiles.assign(static_cast<size_t>(target.cols) * target.rows, 1);
    target.needsFull = true;
    target.pendingCapture = true;
    if (target.metaCapW != capW || target.metaCapH != capH || target.metaCols != target.cols || target.metaRows != target.rows)
        emitCaptureMeta(agent, target);
    return true;
}

static bool ensureCaptureFB(SP<Render::IFramebuffer>& fb, int width, int height) {
    if (width <= 0 || height <= 0 || !g_pHyprRenderer)
        return false;
    if (!fb || static_cast<int>(fb->m_size.x) != width || static_cast<int>(fb->m_size.y) != height) {
        if (fb)
            fb->release();
        fb = g_pHyprRenderer->createFB("lupa-capture");
        if (!fb)
            return false;
        if (!fb->alloc(width, height, DRM_FORMAT_ABGR8888))
            return false;
        fb->setImageDescription(NColorManagement::DEFAULT_SRGB_IMAGE_DESCRIPTION);
    }
    return true;
}

static int onCaptureReadTimer(void* data) {
    auto* raw = static_cast<PendingCaptureBatch*>(data);
    std::shared_ptr<PendingCaptureBatch> batch;
    for (auto& item : g_pendingCaptures) {
        if (item.get() == raw) {
            batch = item;
            break;
        }
    }
    if (!batch)
        return 0;
    if (Render::GL::g_pHyprOpenGL)
        Render::GL::g_pHyprOpenGL->makeEGLCurrent();
    if (!batch->sync) {
        onCaptureReadTimerBatch(batch);
        return 0;
    }
    const GLenum waited = glClientWaitSync(batch->sync, batch->attempts == 0 ? GL_SYNC_FLUSH_COMMANDS_BIT : 0, 0);
    if (waited == GL_ALREADY_SIGNALED || waited == GL_CONDITION_SATISFIED) {
        onCaptureReadTimerBatch(batch);
        return 0;
    }
    ++batch->attempts;
    if (batch->attempts > 200) {
        onCaptureReadTimerBatch(batch);
        return 0;
    }
    if (batch->timer)
        wl_event_source_timer_update(batch->timer, 1);
    return 0;
}

static void onCaptureReadTimerBatch(const std::shared_ptr<PendingCaptureBatch>& batch) {
    if (!batch)
        return;
    if (batch->timer) {
        wl_event_source_remove(batch->timer);
        batch->timer = nullptr;
    }
    auto agent = batch->agent.lock();
    if (!batch->sync || !agent || agent->dead || !agent->pool.base) {
        if (agent && !agent->dead && agent->pool.base) {
            for (const auto& job : batch->jobs)
                poolCancel(agent->pool, job.slot, job.seq);
        }
        if (batch->pbo)
            glDeleteBuffers(1, &batch->pbo);
        if (batch->sync)
            glDeleteSync(batch->sync);
        g_pendingCaptures.erase(std::remove_if(g_pendingCaptures.begin(), g_pendingCaptures.end(), [&](const std::shared_ptr<PendingCaptureBatch>& item) {
                                    return item == batch;
                                }),
                                g_pendingCaptures.end());
        return;
    }
    if (Render::GL::g_pHyprOpenGL)
        Render::GL::g_pHyprOpenGL->makeEGLCurrent();
    glBindBuffer(GL_PIXEL_PACK_BUFFER, batch->pbo);
    void* mapped = glMapBufferRange(GL_PIXEL_PACK_BUFFER, 0, static_cast<GLsizeiptr>(batch->bytes), GL_MAP_READ_BIT);
    if (!mapped) {
        glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
        for (const auto& job : batch->jobs)
            poolCancel(agent->pool, job.slot, job.seq);
        glDeleteBuffers(1, &batch->pbo);
        glDeleteSync(batch->sync);
        g_pendingCaptures.erase(std::remove_if(g_pendingCaptures.begin(), g_pendingCaptures.end(), [&](const std::shared_ptr<PendingCaptureBatch>& item) {
                                    return item == batch;
                                }),
                                g_pendingCaptures.end());
        return;
    }
    const auto* bytes = static_cast<const uint8_t*>(mapped);
    for (const auto& job : batch->jobs) {
        if (job.byteLen > agent->pool.slotBytes || job.slot >= agent->pool.slotCount)
            continue;
        memcpy(poolSlotPtr(agent->pool, job.slot), bytes + job.pboOffset, job.byteLen);
        lupa_media_desc desc{};
        desc.kind = LUPA_MEDIA_KIND_SCREEN_TILE;
        desc.stream_id = job.streamId;
        desc.pts_ns = job.ptsNs;
        desc.width = job.width;
        desc.height = job.height;
        desc.stride = job.width * 4;
        desc.format = LUPA_MEDIA_FORMAT_VIDEO_RGBA8;
        lupa_media_set_tile(&desc, job.tileX, job.tileY);
        desc.slot = job.slot;
        desc.byte_len = job.byteLen;
        desc.frames = job.frameSeq;
        desc.flags = job.flags;
        desc.seq = job.seq;
        if (agent->mediaRing.base && agent->mediaEvtFd >= 0) {
            if (!ringPush(agent->mediaRing, agent->mediaEvtFd, &desc))
                poolCancel(agent->pool, job.slot, job.seq);
        } else {
            poolCancel(agent->pool, job.slot, job.seq);
        }
    }
    glUnmapBuffer(GL_PIXEL_PACK_BUFFER);
    glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
    glDeleteBuffers(1, &batch->pbo);
    glDeleteSync(batch->sync);
    g_pendingCaptures.erase(std::remove_if(g_pendingCaptures.begin(), g_pendingCaptures.end(), [&](const std::shared_ptr<PendingCaptureBatch>& item) {
                                return item == batch;
                            }),
                            g_pendingCaptures.end());
}

static bool captureTarget(AgentState& agent, CaptureTarget& target) {
    auto window = target.window.lock();
    if (!window || !window->mapped())
        return false;
    auto monitor = window->m_monitor.lock();
    if (!monitor || !monitor->m_output)
        return false;
    updateTargetGeometry(agent, target, window, monitor);
    if (!ensureCaptureFB(target.sourceFB, target.srcW, target.srcH) || !ensureCaptureFB(target.captureFB, target.capW, target.capH))
        return false;
    const bool thumbWanted = target.thumbDue || target.pendingThumb;
    const double thumbFactor = std::min(1.0, static_cast<double>(LUPA_TILE_SIZE) / static_cast<double>(std::max(target.capW, target.capH)));
    const int thumbW = std::max(1, static_cast<int>(std::lround(target.capW * thumbFactor)));
    const int thumbH = std::max(1, static_cast<int>(std::lround(target.capH * thumbFactor)));
    bool thumbReady = thumbWanted && ensureCaptureFB(target.thumbFB, thumbW, thumbH);
    target.thumbW = thumbW;
    target.thumbH = thumbH;
    if (!renderWindowToFB(window, monitor, target.sourceFB, target.srcW, target.srcH))
        return false;
    if (!Render::GL::g_pHyprOpenGL)
        return false;
    Render::GL::g_pHyprOpenGL->makeEGLCurrent();
    std::vector<CaptureJob> jobs;
    CaptureJob thumbJob{};
    bool haveThumbJob = false;
    std::vector<size_t> jobTileIndices;
    uint64_t frameSeq = ++target.frameSeq;
    const uint64_t pts = target.pendingPtsNs ? target.pendingPtsNs : nowNs();
    for (int row = 0; row < target.rows; ++row) {
        for (int col = 0; col < target.cols; ++col) {
            const size_t index = static_cast<size_t>(row) * target.cols + col;
            if (index >= target.dirtyTiles.size() || !target.dirtyTiles[index])
                continue;
            const uint32_t tileX = static_cast<uint32_t>(col) * LUPA_TILE_SIZE;
            const uint32_t tileY = static_cast<uint32_t>(row) * LUPA_TILE_SIZE;
            const uint32_t tileW = std::min<uint32_t>(LUPA_TILE_SIZE, static_cast<uint32_t>(target.capW) - tileX);
            const uint32_t tileH = std::min<uint32_t>(LUPA_TILE_SIZE, static_cast<uint32_t>(target.capH) - tileY);
            const uint64_t seq = ++g_captureSeq;
            if (seq == 0)
                continue;
            const int slot = poolAlloc(agent.pool, seq);
            if (slot < 0 || static_cast<uint64_t>(tileW) * tileH * 4 > agent.pool.slotBytes)
                continue;
            CaptureJob job{};
            job.window = target.windowAddr;
            job.streamId = target.streamId;
            job.ptsNs = pts;
            job.frameSeq = frameSeq;
            job.slot = static_cast<uint32_t>(slot);
            job.seq = seq;
            job.tileX = tileX;
            job.tileY = tileY;
            job.width = tileW;
            job.height = tileH;
            job.flags = target.needsFull ? LUPA_MEDIA_FLAG_FULL : 0;
            job.byteLen = tileW * tileH * 4;
            jobs.push_back(job);
            jobTileIndices.push_back(index);
        }
    }
    if (!jobs.empty())
        jobs.back().flags |= LUPA_MEDIA_FLAG_LAST;
    if (thumbReady) {
        const uint32_t byteLen = static_cast<uint32_t>(thumbW) * static_cast<uint32_t>(thumbH) * 4;
        const uint64_t seq = ++g_captureSeq;
        const int slot = seq ? poolAlloc(agent.pool, seq) : -1;
        if (slot >= 0 && byteLen <= agent.pool.slotBytes) {
            thumbJob.window = target.windowAddr;
            thumbJob.streamId = target.streamId;
            thumbJob.ptsNs = target.pendingPtsNs ? target.pendingPtsNs : nowNs();
            thumbJob.frameSeq = frameSeq;
            thumbJob.slot = static_cast<uint32_t>(slot);
            thumbJob.seq = seq;
            thumbJob.width = static_cast<uint32_t>(thumbW);
            thumbJob.height = static_cast<uint32_t>(thumbH);
            thumbJob.flags = LUPA_MEDIA_FLAG_THUMBNAIL;
            thumbJob.byteLen = byteLen;
            haveThumbJob = true;
        } else {
            target.thumbDue = false;
            target.pendingThumb = false;
        }
    }
    if (jobs.empty() && !haveThumbJob)
        return false;
    {
        Render::GL::CFramebufferBindingGuard bindings{Render::GL::g_pHyprOpenGL};
        auto* srcGL = static_cast<Render::GL::CGLFramebuffer*>(target.sourceFB.get());
        auto* capGL = static_cast<Render::GL::CGLFramebuffer*>(target.captureFB.get());
        auto* thumbGL = thumbReady ? static_cast<Render::GL::CGLFramebuffer*>(target.thumbFB.get()) : nullptr;
        Render::GL::g_pHyprOpenGL->disableScissor();
        Render::GL::g_pHyprOpenGL->bindFramebuffer(GL_READ_FRAMEBUFFER, srcGL->getFBID());
        Render::GL::g_pHyprOpenGL->bindFramebuffer(GL_DRAW_FRAMEBUFFER, capGL->getFBID());
        glBlitFramebuffer(0, 0, target.srcW, target.srcH, 0, 0, target.capW, target.capH, GL_COLOR_BUFFER_BIT, GL_LINEAR);
        if (thumbReady && thumbGL) {
            Render::GL::g_pHyprOpenGL->bindFramebuffer(GL_READ_FRAMEBUFFER, capGL->getFBID());
            Render::GL::g_pHyprOpenGL->bindFramebuffer(GL_DRAW_FRAMEBUFFER, thumbGL->getFBID());
            glBlitFramebuffer(0, 0, target.capW, target.capH, 0, 0, thumbW, thumbH, GL_COLOR_BUFFER_BIT, GL_LINEAR);
        }
        uint32_t offset = 0;
        for (size_t i = 0; i < jobs.size(); ++i) {
            jobs[i].pboOffset = offset;
            offset += jobs[i].byteLen;
        }
        if (haveThumbJob) {
            thumbJob.pboOffset = offset;
            offset += thumbJob.byteLen;
        }
        GLuint pbo = 0;
        glGenBuffers(1, &pbo);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, pbo);
        glBufferData(GL_PIXEL_PACK_BUFFER, static_cast<GLsizeiptr>(offset), nullptr, GL_STREAM_READ);
        glPixelStorei(GL_PACK_ALIGNMENT, 1);
        if (!jobs.empty())
            Render::GL::g_pHyprOpenGL->bindFramebuffer(GL_READ_FRAMEBUFFER, capGL->getFBID());
        for (const auto& job : jobs) {
            glReadPixels(static_cast<GLint>(job.tileX), static_cast<GLint>(job.tileY), static_cast<GLsizei>(job.width), static_cast<GLsizei>(job.height),
                         GL_RGBA, GL_UNSIGNED_BYTE, reinterpret_cast<void*>(static_cast<uintptr_t>(job.pboOffset)));
        }
        if (haveThumbJob && thumbGL) {
            Render::GL::g_pHyprOpenGL->bindFramebuffer(GL_READ_FRAMEBUFFER, thumbGL->getFBID());
            glReadPixels(0, 0, static_cast<GLsizei>(thumbJob.width), static_cast<GLsizei>(thumbJob.height), GL_RGBA, GL_UNSIGNED_BYTE,
                         reinterpret_cast<void*>(static_cast<uintptr_t>(thumbJob.pboOffset)));
        }
        glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
        glPixelStorei(GL_PACK_ALIGNMENT, 4);
        GLsync sync = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
        if (!g_pCompositor || !g_pCompositor->m_wlEventLoop || !sync) {
            for (const auto& job : jobs)
                poolCancel(agent.pool, job.slot, job.seq);
            if (haveThumbJob)
                poolCancel(agent.pool, thumbJob.slot, thumbJob.seq);
            glDeleteBuffers(1, &pbo);
            if (sync)
                glDeleteSync(sync);
            return false;
        }
        auto batch = std::make_shared<PendingCaptureBatch>();
        batch->pbo = pbo;
        batch->sync = sync;
        batch->bytes = offset;
        batch->jobs = jobs;
        if (haveThumbJob)
            batch->jobs.push_back(thumbJob);
        batch->agent = agent.self;
        batch->timer = wl_event_loop_add_timer(g_pCompositor->m_wlEventLoop, onCaptureReadTimer, batch.get());
        if (!batch->timer) {
            for (const auto& job : batch->jobs)
                poolCancel(agent.pool, job.slot, job.seq);
            glDeleteBuffers(1, &pbo);
            glDeleteSync(sync);
            return false;
        }
        g_pendingCaptures.push_back(batch);
        wl_event_source_timer_update(batch->timer, 1);
    }
    for (const size_t index : jobTileIndices) {
        if (index < target.dirtyTiles.size())
            target.dirtyTiles[index] = 0;
    }
    target.needsFull = false;
    target.pendingPtsNs = 0;
    target.pendingThumb = false;
    target.thumbDue = false;
    return true;
}

static bool markSurfaceDamageTiles(CaptureTarget& target, const PHLWINDOW& window, const CRegion& surfaceDamage) {
    if (surfaceDamage.empty() || target.cols <= 0 || target.rows <= 0)
        return false;
    Vector2D surfSize = window->size(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
    auto surface = target.surface.lock();
    if (surface && surface->m_current.size.x > 0 && surface->m_current.size.y > 0)
        surfSize = surface->m_current.size;
    if (surfSize.x <= 0 || surfSize.y <= 0)
        return false;
    const double sx = static_cast<double>(target.capW) / surfSize.x;
    const double sy = static_cast<double>(target.capH) / surfSize.y;
    bool any = false;
    surfaceDamage.forEachRect([&](const pixman_box32_t& rect) {
        int x1 = std::max(0, static_cast<int>(std::floor(rect.x1 * sx)));
        int y1 = std::max(0, static_cast<int>(std::floor(rect.y1 * sy)));
        int x2 = std::min(target.capW, static_cast<int>(std::ceil(rect.x2 * sx)));
        int y2 = std::min(target.capH, static_cast<int>(std::ceil(rect.y2 * sy)));
        if (x2 <= x1 || y2 <= y1)
            return;
        const int col0 = x1 / static_cast<int>(LUPA_TILE_SIZE);
        const int col1 = (x2 - 1) / static_cast<int>(LUPA_TILE_SIZE);
        const int row0 = y1 / static_cast<int>(LUPA_TILE_SIZE);
        const int row1 = (y2 - 1) / static_cast<int>(LUPA_TILE_SIZE);
        for (int row = row0; row <= row1; ++row) {
            for (int col = col0; col <= col1; ++col) {
                const size_t index = static_cast<size_t>(row) * target.cols + col;
                if (index < target.dirtyTiles.size()) {
                    target.dirtyTiles[index] = 1;
                    any = true;
                }
            }
        }
    });
    return any;
}

static void markDamageTiles(CaptureTarget& target, const PHLMONITOR& monitor, const PHLWINDOW& window, const CRegion& monitorDamage) {
    const Vector2D pos = window->position(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
    const Vector2D size = window->size(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
    CBox winBox = {pos.x - monitor->m_position.x, pos.y - monitor->m_position.y, size.x, size.y};
    winBox.scale(monitor->m_scale).round();
    CRegion dmg = monitorDamage.copy();
    dmg.intersect(winBox);
    bool any = false;
    if (!dmg.empty() && winBox.w > 0 && winBox.h > 0) {
        const double sx = static_cast<double>(target.capW) / winBox.w;
        const double sy = static_cast<double>(target.capH) / winBox.h;
        dmg.forEachRect([&](const pixman_box32_t& rect) {
            int x1 = std::max(0, static_cast<int>(std::floor((rect.x1 - winBox.x) * sx)));
            int y1 = std::max(0, static_cast<int>(std::floor((rect.y1 - winBox.y) * sy)));
            int x2 = std::min(target.capW, static_cast<int>(std::ceil((rect.x2 - winBox.x) * sx)));
            int y2 = std::min(target.capH, static_cast<int>(std::ceil((rect.y2 - winBox.y) * sy)));
            if (x2 <= x1 || y2 <= y1)
                return;
            const int col0 = x1 / static_cast<int>(LUPA_TILE_SIZE);
            const int col1 = (x2 - 1) / static_cast<int>(LUPA_TILE_SIZE);
            const int row0 = y1 / static_cast<int>(LUPA_TILE_SIZE);
            const int row1 = (y2 - 1) / static_cast<int>(LUPA_TILE_SIZE);
            for (int row = row0; row <= row1; ++row) {
                for (int col = col0; col <= col1; ++col) {
                    const size_t index = static_cast<size_t>(row) * target.cols + col;
                    if (index < target.dirtyTiles.size()) {
                        target.dirtyTiles[index] = 1;
                        any = true;
                    }
                }
            }
        });
    }
    if (target.commitPending && !any) {
        for (uint8_t& tile : target.dirtyTiles)
            tile = 1;
    }
}

static void flushPendingCaptures() {
    if (g_capturing)
        return;
    g_capturing = true;
    for (auto& holder : g_agents) {
        if (!holder || holder->dead || !holder->capture)
            continue;
        for (auto& [addr, targetPtr] : holder->captureTargets) {
            CaptureTarget& target = *targetPtr;
            if (target.dead)
                continue;
            auto window = target.window.lock();
            if (!window || !window->mapped())
                continue;
            bool want = false;
            if (target.needsFull) {
                std::fill(target.dirtyTiles.begin(), target.dirtyTiles.end(), 1);
                if (!target.pendingPtsNs)
                    target.pendingPtsNs = nowNs();
                want = true;
            } else if (target.commitHasDamage) {
                if (markSurfaceDamageTiles(target, window, target.commitDamage)) {
                    target.pendingPtsNs = target.lastCommitNs;
                    want = true;
                }
                target.commitHasDamage = false;
                target.commitDamage.clear();
            }
            if (target.thumbDue) {
                target.pendingThumb = true;
                if (!target.pendingPtsNs)
                    target.pendingPtsNs = nowNs();
                want = true;
            }
            if (!want)
                continue;
            target.pendingCapture = true;
            captureTarget(*holder, target);
            target.pendingCapture = false;
        }
    }
    g_capturing = false;
}

static void scheduleCaptureFlush() {
    if (g_captureFlushScheduled || !g_pEventLoopManager)
        return;
    g_captureFlushScheduled = true;
    g_pEventLoopManager->doLater([]() {
        g_captureFlushScheduled = false;
        flushPendingCaptures();
    });
}

static void onCaptureRenderStage(const Event::SRenderStageEvent& ev) {
    if (g_capturing || !ev.monitor)
        return;
    if (ev.stage == RENDER_LAST_MOMENT && ev.context) {
        const CRegion damage = ev.context->get().m_data.damage.copy();
        for (auto& holder : g_agents) {
            if (!holder || holder->dead || !holder->capture)
                continue;
            for (auto& [addr, targetPtr] : holder->captureTargets) {
                CaptureTarget& target = *targetPtr;
                if (target.dead)
                    continue;
                auto window = target.window.lock();
                if (!window || !window->mapped())
                    continue;
                auto monitor = window->m_monitor.lock();
                if (monitor != ev.monitor)
                    continue;
                updateTargetGeometry(*holder, target, window, monitor);
                if (target.commitPending) {
                    markDamageTiles(target, monitor, window, damage);
                    target.commitPending = false;
                    target.pendingPtsNs = target.lastCommitNs;
                    for (uint8_t tile : target.dirtyTiles) {
                        if (tile) {
                            target.pendingCapture = true;
                            break;
                        }
                    }
                }
            }
        }
        return;
    }
    if (ev.stage == RENDER_POST) {
        g_capturing = true;
        for (auto& holder : g_agents) {
            if (!holder || holder->dead || !holder->capture)
                continue;
            for (auto& [addr, targetPtr] : holder->captureTargets) {
                CaptureTarget& target = *targetPtr;
                if (!target.pendingCapture)
                    continue;
                target.pendingCapture = false;
                captureTarget(*holder, target);
            }
        }
        g_capturing = false;
    }
}

static int onThumbnailTimer(void* data) {
    (void)data;
    const uint64_t now = nowNs();
    for (auto& holder : g_agents) {
        if (!holder || holder->dead || !holder->capture)
            continue;
        for (auto& [addr, targetPtr] : holder->captureTargets) {
            CaptureTarget& target = *targetPtr;
            if (target.dead)
                continue;
            auto window = target.window.lock();
            if (!window || !window->mapped())
                continue;
            if (now >= target.nextThumbNs) {
                target.thumbDue = true;
                target.nextThumbNs = now + static_cast<uint64_t>(g_thumbIntervalMs) * 1000000ULL;
                scheduleCaptureFlush();
            }
        }
    }
    return 0;
}

static void updateCaptureInfrastructure() {
    const bool need = g_captureTargetCount > 0;
    if (need && !g_renderStageListener)
        g_renderStageListener = Event::bus()->m_events.render.stage.listen([](const Event::SRenderStageEvent& ev) { onCaptureRenderStage(ev); });
    if (!need && g_renderStageListener)
        g_renderStageListener.reset();
    if (need && !g_thumbTimer && g_pCompositor && g_pCompositor->m_wlEventLoop) {
        g_thumbTimer = wl_event_loop_add_timer(g_pCompositor->m_wlEventLoop, onThumbnailTimer, nullptr);
        if (g_thumbTimer)
            wl_event_source_timer_update(g_thumbTimer, g_thumbIntervalMs);
    }
    if (!need && g_thumbTimer) {
        wl_event_source_remove(g_thumbTimer);
        g_thumbTimer = nullptr;
    }
}

static void removeCaptureTarget(AgentState& agent, uint64_t address) {
    auto it = agent.captureTargets.find(address);
    if (it == agent.captureTargets.end())
        return;
    if (it->second) {
        it->second->dead = true;
        it->second->commitListener.reset();
        if (it->second->sourceFB)
            it->second->sourceFB->release();
        if (it->second->captureFB)
            it->second->captureFB->release();
        if (it->second->thumbFB)
            it->second->thumbFB->release();
    }
    agent.captureTargets.erase(it);
    g_captureTargetCount = std::max(0, g_captureTargetCount - 1);
    updateCaptureInfrastructure();
}

static void clearCaptureTargets(AgentState& agent) {
    for (auto& [addr, target] : agent.captureTargets) {
        if (target) {
            target->dead = true;
            target->commitListener.reset();
            if (target->sourceFB)
                target->sourceFB->release();
            if (target->captureFB)
                target->captureFB->release();
            if (target->thumbFB)
                target->thumbFB->release();
        }
    }
    g_captureTargetCount = std::max(0, g_captureTargetCount - static_cast<int>(agent.captureTargets.size()));
    agent.captureTargets.clear();
    updateCaptureInfrastructure();
}

static void removeCaptureTargetsForWindow(uint64_t address) {
    if (!address)
        return;
    for (auto& holder : g_agents) {
        if (holder && !holder->dead)
            removeCaptureTarget(*holder, address);
    }
}

static CaptureTarget* ensureCaptureTarget(AgentState& agent, const PHLWINDOW& window) {
    if (!agent.capture || !window)
        return nullptr;
    const uint64_t address = windowAddress(window);
    auto existing = agent.captureTargets.find(address);
    if (existing != agent.captureTargets.end())
        return existing->second.get();
    auto target = std::make_unique<CaptureTarget>();
    target->windowAddr = address;
    target->streamId = agent.nextStreamId++;
    target->window = window;
    auto surface = window->getSolitaryResource();
    if (!surface)
        surface = window->wlSurface()->resource();
    target->surface = surface;
    if (surface) {
        CaptureTarget* raw = target.get();
        target->commitListener = surface->m_events.commit.listen([raw]() {
            raw->lastCommitNs = nowNs();
            auto surf = raw->surface.lock();
            if (!surf) {
                raw->commitPending = true;
                return;
            }
            const auto& state = surf->m_current;
            CRegion rawDamage = state.bufferDamage.copy();
            if (rawDamage.empty() || state.bufferSize.x <= 0 || state.bufferSize.y <= 0 || state.size.x <= 0 || state.size.y <= 0) {
                raw->commitPending = true;
                return;
            }
            if (state.transform != WL_OUTPUT_TRANSFORM_NORMAL)
                rawDamage.transform(Math::wlTransformToHyprutils(state.transform), state.bufferSize.x, state.bufferSize.y);
            rawDamage.scale({state.size.x / state.bufferSize.x, state.size.y / state.bufferSize.y});
            raw->commitDamage = rawDamage;
            raw->commitHasDamage = true;
            raw->commitPending = false;
            scheduleCaptureFlush();
        });
    }
    target->nextThumbNs = nowNs() + static_cast<uint64_t>(g_thumbIntervalMs) * 1000000ULL;
    auto monitor = window->m_monitor.lock();
    if (monitor)
        updateTargetGeometry(agent, *target, window, monitor);
    CaptureTarget* raw = target.get();
    agent.captureTargets[address] = std::move(target);
    ++g_captureTargetCount;
    updateCaptureInfrastructure();
    scheduleCaptureFlush();
    return raw;
}

struct Stroke {
    uint32_t code = 0;
    bool     shift = false;
    bool     valid = false;
};

static bool decodeUtf8Text(const std::string& text, std::vector<uint32_t>& out) {
    size_t i = 0;
    while (i < text.size()) {
        const unsigned char c = static_cast<unsigned char>(text[i]);
        uint32_t cp = 0;
        size_t extra = 0;
        if (c < 0x80) {
            cp = c;
            extra = 0;
        } else if ((c & 0xE0) == 0xC0) {
            cp = c & 0x1F;
            extra = 1;
        } else if ((c & 0xF0) == 0xE0) {
            cp = c & 0x0F;
            extra = 2;
        } else if ((c & 0xF8) == 0xF0) {
            cp = c & 0x07;
            extra = 3;
        } else {
            return false;
        }
        if (extra > 0 && i + extra >= text.size())
            return false;
        for (size_t j = 1; j <= extra; ++j) {
            const unsigned char cc = static_cast<unsigned char>(text[i + j]);
            if ((cc & 0xC0) != 0x80)
                return false;
            cp = (cp << 6) | (cc & 0x3F);
        }
        if ((extra == 1 && cp < 0x80) || (extra == 2 && cp < 0x800) || (extra == 3 && cp < 0x10000) || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF))
            return false;
        out.push_back(cp);
        i += extra + 1;
    }
    return true;
}

static xkb_context* g_xkbContext = nullptr;
static xkb_keymap* g_xkbKeymap = nullptr;
static int g_keymapFd = -1;
static std::string g_keymapText;
static std::string g_keymapSource;
static uint64_t g_keymapGen = 1;
static std::vector<int> g_keymapFds;

struct SeatGlobalInfo {
    int         index = 0;
    std::string name;
};

struct LupaSeatResource {
    SP<CWlSeat> wl;
    int         index = 0;
    bool        dead = false;
};

struct LupaPointerResource {
    SP<CWlPointer>         wl;
    int                    index = 0;
    bool                   dead = false;
    WP<CWLSurfaceResource> focus;
};

struct LupaKeyboardResource {
    SP<CWlKeyboard>        wl;
    int                    index = 0;
    bool                   dead = false;
    WP<CWLSurfaceResource> focus;
};

static std::vector<std::unique_ptr<SeatGlobalInfo>> g_seatGlobalInfos;
static std::vector<wl_global*> g_wlGlobals;
static std::vector<std::unique_ptr<LupaSeatResource>> g_seatResources;
static std::vector<std::unique_ptr<LupaPointerResource>> g_pointerResources;
static std::vector<std::unique_ptr<LupaKeyboardResource>> g_keyboardResources;
static std::vector<SP<CWlTouch>> g_touchResources;
static int g_seatCount = 0;
static SP<Config::Values::CIntValue> g_seatCountValue;
static SP<Config::Values::CFloatValue> g_captureScaleValue;
static SP<Config::Values::CIntValue> g_thumbnailMsValue;
static SP<Config::Values::CIntValue> g_doubleEscMsValue;
static int g_doubleEscMs = LUPA_DOUBLE_ESC_MS_DEFAULT;
static bool g_lastEscValid = false;
static uint64_t g_lastEscNs = 0;
static bool g_escDown = false;

static std::string physicalKeymapText() {
    auto keyboard = g_pSeatManager ? g_pSeatManager->m_keyboard.lock() : SP<IKeyboard>{};
    if (keyboard && !keyboard->m_xkbKeymapV1String.empty())
        return keyboard->m_xkbKeymapV1String;
    return {};
}

static void resendKeymapToResources();

static bool buildKeymap(const std::string& sourceText) {
    xkb_context* context = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (!context)
        return false;
    xkb_keymap* map = nullptr;
    if (!sourceText.empty()) {
        map = xkb_keymap_new_from_string(context, sourceText.c_str(), XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
        if (!map) {
            xkb_context_unref(context);
            return false;
        }
    } else {
        const xkb_rule_names names{"evdev", "pc105", "us", "", ""};
        map = xkb_keymap_new_from_names(context, &names, XKB_KEYMAP_COMPILE_NO_FLAGS);
        if (!map) {
            xkb_context_unref(context);
            return false;
        }
    }
    char* serialized = xkb_keymap_get_as_string(map, XKB_KEYMAP_FORMAT_TEXT_V1);
    if (!serialized) {
        xkb_keymap_unref(map);
        xkb_context_unref(context);
        return false;
    }
    std::string text(serialized);
    free(serialized);
    const int fd = memfd_create("lupa-keymap", MFD_CLOEXEC);
    if (fd < 0) {
        xkb_keymap_unref(map);
        xkb_context_unref(context);
        return false;
    }
    const size_t length = text.size() + 1;
    if (ftruncate(fd, static_cast<off_t>(length)) != 0) {
        close(fd);
        xkb_keymap_unref(map);
        xkb_context_unref(context);
        return false;
    }
    size_t offset = 0;
    while (offset < length) {
        const ssize_t written = pwrite(fd, text.c_str() + offset, length - offset, static_cast<off_t>(offset));
        if (written < 0 && errno == EINTR)
            continue;
        if (written <= 0) {
            close(fd);
            xkb_keymap_unref(map);
            xkb_context_unref(context);
            return false;
        }
        offset += static_cast<size_t>(written);
    }
    if (g_xkbKeymap)
        xkb_keymap_unref(g_xkbKeymap);
    if (g_xkbContext)
        xkb_context_unref(g_xkbContext);
    g_xkbContext = context;
    g_xkbKeymap = map;
    g_keymapFd = fd;
    g_keymapText = text;
    g_keymapSource = sourceText;
    g_keymapFds.push_back(fd);
    ++g_keymapGen;
    return true;
}

static bool ensureKeymap() {
    const std::string physical = physicalKeymapText();
    if (!physical.empty()) {
        if (g_xkbKeymap && g_keymapFd >= 0 && g_keymapSource == physical)
            return true;
        if (buildKeymap(physical)) {
            resendKeymapToResources();
            return true;
        }
    }
    if (g_xkbKeymap && g_keymapFd >= 0 && g_keymapSource.empty())
        return true;
    const bool ok = buildKeymap({});
    if (ok)
        resendKeymapToResources();
    return ok;
}

static void repeatInfo(int& rate, int& delay) {
    rate = 25;
    delay = 600;
    auto keyboard = g_pSeatManager ? g_pSeatManager->m_keyboard.lock() : SP<IKeyboard>{};
    if (keyboard) {
        rate = std::max(0, keyboard->m_repeatRate);
        delay = std::max(0, keyboard->m_repeatDelay);
    }
}

static void resendKeymapToResources() {
    if (g_keymapFd < 0)
        return;
    int rate = 25;
    int delay = 600;
    repeatInfo(rate, delay);
    for (auto& entry : g_keyboardResources) {
        if (!entry || entry->dead || !entry->wl || !entry->wl->resource())
            continue;
        entry->wl->sendKeymap(WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, g_keymapFd, static_cast<uint32_t>(g_keymapText.size() + 1));
        if (entry->wl->version() >= 4)
            entry->wl->sendRepeatInfo(rate, delay);
    }
}

static void addPointerResource(CWlSeat* seat, uint32_t id, int index) {
    auto entry = std::make_unique<LupaPointerResource>();
    entry->index = index;
    entry->wl = makeShared<CWlPointer>(seat->client(), seat->version(), id);
    if (!entry->wl->resource()) {
        seat->noMemory();
        return;
    }
    auto* raw = entry.get();
    entry->wl->setData(nullptr);
    entry->wl->setRelease([raw](CWlPointer*) { raw->dead = true; });
    entry->wl->setOnDestroy([raw](CWlPointer*) { raw->dead = true; });
    entry->wl->setSetCursor([](CWlPointer*, uint32_t, wl_resource*, int32_t, int32_t) {});
    g_pointerResources.push_back(std::move(entry));
}

static void addKeyboardResource(CWlSeat* seat, uint32_t id, int index) {
    ensureKeymap();
    if (g_keymapFd < 0) {
        seat->noMemory();
        return;
    }
    auto entry = std::make_unique<LupaKeyboardResource>();
    entry->index = index;
    entry->wl = makeShared<CWlKeyboard>(seat->client(), seat->version(), id);
    if (!entry->wl->resource()) {
        seat->noMemory();
        return;
    }
    auto* raw = entry.get();
    entry->wl->setData(nullptr);
    entry->wl->setRelease([raw](CWlKeyboard*) { raw->dead = true; });
    entry->wl->setOnDestroy([raw](CWlKeyboard*) { raw->dead = true; });
    int rate = 25;
    int delay = 600;
    repeatInfo(rate, delay);
    entry->wl->sendKeymap(WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, g_keymapFd, static_cast<uint32_t>(g_keymapText.size() + 1));
    if (entry->wl->version() >= 4)
        entry->wl->sendRepeatInfo(rate, delay);
    g_keyboardResources.push_back(std::move(entry));
}

static void addTouchResource(CWlSeat* seat, uint32_t id) {
    auto touch = makeShared<CWlTouch>(seat->client(), seat->version(), id);
    if (!touch->resource()) {
        seat->noMemory();
        return;
    }
    touch->setData(nullptr);
    touch->setRelease([](CWlTouch*) {});
    touch->setOnDestroy([](CWlTouch*) {});
    g_touchResources.push_back(touch);
}

static void bindAgentSeat(wl_client* client, void* data, uint32_t version, uint32_t id) {
    auto* info = static_cast<SeatGlobalInfo*>(data);
    if (!info)
        return;
    auto entry = std::make_unique<LupaSeatResource>();
    entry->index = info->index;
    entry->wl = makeShared<CWlSeat>(client, std::min(version, 9u), id);
    if (!entry->wl->resource()) {
        wl_client_post_no_memory(client);
        return;
    }
    auto* raw = entry.get();
    entry->wl->setData(nullptr);
    entry->wl->setRelease([raw](CWlSeat*) { raw->dead = true; });
    entry->wl->setOnDestroy([raw](CWlSeat*) { raw->dead = true; });
    const int index = info->index;
    entry->wl->setGetPointer([index](CWlSeat* seat, uint32_t child) { addPointerResource(seat, child, index); });
    entry->wl->setGetKeyboard([index](CWlSeat* seat, uint32_t child) { addKeyboardResource(seat, child, index); });
    entry->wl->setGetTouch([index](CWlSeat* seat, uint32_t child) { addTouchResource(seat, child); });
    if (version >= 2)
        entry->wl->sendName(info->name.c_str());
    ensureKeymap();
    entry->wl->sendCapabilities(static_cast<wl_seat_capability>(WL_SEAT_CAPABILITY_POINTER | (g_keymapFd >= 0 ? WL_SEAT_CAPABILITY_KEYBOARD : 0)));
    g_seatResources.push_back(std::move(entry));
}

static void drainCommands(const std::shared_ptr<AgentState>& holder);

class Injector {
  public:
    virtual ~Injector() = default;
    virtual int apply(AgentState& agent, PHLWINDOW window, const lupa_input_op& op, uint32_t& error) = 0;
    virtual int applyText(AgentState& agent, PHLWINDOW window, const lupa_input_op& op, const std::string& text, uint32_t& error) = 0;
    virtual void releaseHeld(AgentState& agent, PHLWINDOW window) = 0;
};

static constexpr size_t LUPA_MAX_TEMP_KEYS = 200;

static int writeKeymapTextFd(const std::string& text) {
    const int fd = memfd_create("lupa-keymap", MFD_CLOEXEC);
    if (fd < 0)
        return -1;
    const size_t length = text.size() + 1;
    if (ftruncate(fd, static_cast<off_t>(length)) != 0) {
        close(fd);
        return -1;
    }
    size_t offset = 0;
    while (offset < length) {
        const ssize_t written = pwrite(fd, text.c_str() + offset, length - offset, static_cast<off_t>(offset));
        if (written < 0 && errno == EINTR)
            continue;
        if (written <= 0) {
            close(fd);
            return -1;
        }
        offset += static_cast<size_t>(written);
    }
    return fd;
}

static bool codepointKeysymName(uint32_t cp, std::string& out) {
    xkb_keysym_t keysym = XKB_KEY_NoSymbol;
    if (cp == '\n' || cp == '\r')
        keysym = XKB_KEY_Return;
    else if (cp == '\t')
        keysym = XKB_KEY_Tab;
    else if (cp == '\b')
        keysym = XKB_KEY_BackSpace;
    else
        keysym = xkb_utf32_to_keysym(cp);
    if (keysym == XKB_KEY_NoSymbol)
        return false;
    char name[64];
    const int count = xkb_keysym_get_name(keysym, name, sizeof(name));
    if (count <= 0 || count >= static_cast<int>(sizeof(name)))
        return false;
    out.assign(name, static_cast<size_t>(count));
    return true;
}

struct TypingSegment {
    std::string           keymap;
    std::vector<uint32_t> evdev;
};

static bool buildTypingSegments(const std::string& text, std::vector<TypingSegment>& out, uint32_t& error) {
    out.clear();
    std::vector<uint32_t> codepoints;
    if (!decodeUtf8Text(text, codepoints)) {
        error = LUPA_ERR_BAD_TEXT;
        return false;
    }
    size_t pos = 0;
    while (pos < codepoints.size()) {
        std::unordered_map<uint32_t, uint32_t> index;
        std::vector<uint32_t> unique;
        std::vector<uint32_t> evdevs;
        while (pos < codepoints.size()) {
            const uint32_t cp = codepoints[pos];
            auto it = index.find(cp);
            if (it == index.end()) {
                if (unique.size() >= LUPA_MAX_TEMP_KEYS)
                    break;
                const uint32_t idx = static_cast<uint32_t>(unique.size());
                index.emplace(cp, idx);
                unique.push_back(cp);
                it = index.find(cp);
            }
            evdevs.push_back(1u + it->second);
            ++pos;
        }
        if (unique.empty()) {
            error = LUPA_ERR_UNMAPPABLE;
            return false;
        }
        std::string keymap = "xkb_keymap {\n xkb_keycodes \"lupa\" {\n  minimum = 8;\n  maximum = 255;\n";
        for (size_t i = 0; i < unique.size(); ++i) {
            char line[64];
            snprintf(line, sizeof(line), "  <K%03zu> = %zu;\n", i, 9 + i);
            keymap += line;
        }
        keymap += " };\n xkb_types \"lupa\" {\n  type \"ONE_LEVEL\" {\n   modifiers = none;\n   level_name[Level1] = \"Any\";\n  };\n };\n xkb_compatibility \"lupa\" {\n  interpret Any+AnyOf(all) { action = SetMods(modifiers=modMapMods,clearLocks); };\n };\n xkb_symbols \"lupa\" {\n";
        for (size_t i = 0; i < unique.size(); ++i) {
            std::string name;
            if (!codepointKeysymName(unique[i], name)) {
                error = LUPA_ERR_UNMAPPABLE;
                return false;
            }
            char line[512];
            snprintf(line, sizeof(line), "  key <K%03zu> { [ %s ] };\n", i, name.c_str());
            keymap += line;
        }
        keymap += " };\n};\n";
        xkb_context* ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
        if (!ctx) {
            error = LUPA_ERR_UNMAPPABLE;
            return false;
        }
        xkb_keymap* compiled = xkb_keymap_new_from_string(ctx, keymap.c_str(), XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
        xkb_context_unref(ctx);
        if (!compiled) {
            error = LUPA_ERR_UNMAPPABLE;
            return false;
        }
        xkb_keymap_unref(compiled);
        out.push_back(TypingSegment{std::move(keymap), std::move(evdevs)});
    }
    error = 0;
    return true;
}

class LupaTempKeyboard : public IKeyboard {
  public:
    LupaTempKeyboard(const std::string& text, int fd) {
        m_xkbKeymapV1String = text;
        m_xkbKeymapV1FD = CFileDescriptor(fd);
    }
    uint32_t getCapabilities() override {
        return HID_INPUT_CAPABILITY_KEYBOARD;
    }
    bool isVirtual() const override {
        return true;
    }
    SP<Aquamarine::IKeyboard> aq() override {
        return SP<Aquamarine::IKeyboard>{};
    }
};

class HandoverInjector : public Injector {
  private:
    static SP<CWLSurfaceResource> surfaceFor(const PHLWINDOW& window) {
        if (!window || !window->mapped())
            return {};
        auto surface = window->getSolitaryResource();
        if (!surface || !surface->good())
            return {};
        return surface;
    }

    static std::vector<SP<CWLPointerResource>> pointersFor(wl_client* client) {
        std::vector<SP<CWLPointerResource>> out;
        if (!g_pSeatManager || !client)
            return out;
        auto seat = g_pSeatManager->seatResourceForClient(client);
        if (!seat)
            return out;
        for (auto& weak : seat->m_pointers) {
            auto ptr = weak.lock();
            if (ptr && ptr->good())
                out.push_back(ptr);
        }
        return out;
    }

    static std::vector<SP<CWLKeyboardResource>> keyboardsFor(wl_client* client) {
        std::vector<SP<CWLKeyboardResource>> out;
        if (!g_pSeatManager || !client)
            return out;
        auto seat = g_pSeatManager->seatResourceForClient(client);
        if (!seat)
            return out;
        for (auto& weak : seat->m_keyboards) {
            auto keeb = weak.lock();
            if (keeb && keeb->good())
                out.push_back(keeb);
        }
        return out;
    }

    static uint32_t xkbBit(const char* name) {
        auto keyboard = g_pSeatManager ? g_pSeatManager->m_keyboard.lock() : SP<IKeyboard>{};
        if (!keyboard || !keyboard->m_xkbKeymap)
            return 0;
        const xkb_mod_index_t index = xkb_keymap_mod_get_index(keyboard->m_xkbKeymap, name);
        if (index == XKB_MOD_INVALID)
            return 0;
        return 1u << index;
    }

    static uint32_t computeMods(const AgentState& agent) {
        uint32_t mods = 0;
        for (const uint32_t key : agent.heldMods) {
            if (key == 42 || key == 54)
                mods |= xkbBit(XKB_MOD_NAME_SHIFT);
            else if (key == 29 || key == 97)
                mods |= xkbBit(XKB_MOD_NAME_CTRL);
            else if (key == 56 || key == 100)
                mods |= xkbBit(XKB_MOD_NAME_ALT);
            else if (key == 125 || key == 126)
                mods |= xkbBit(XKB_MOD_NAME_LOGO);
        }
        return mods;
    }

    static void sendMods(AgentState& agent, const std::vector<SP<CWLKeyboardResource>>& keyboards) {
        const uint32_t mods = computeMods(agent);
        agent.modsDepressed = mods;
        for (auto& keyboard : keyboards)
            keyboard->sendMods(mods, 0, 0, 0);
    }

    static bool syntheticFocus(const SP<CWLSurfaceResource>& previous, bool keyboard) {
        if (!previous || !g_pSeatManager)
            return false;
        auto focus = keyboard ? g_pSeatManager->m_state.keyboardFocus.lock() : g_pSeatManager->m_state.pointerFocus.lock();
        if (!focus)
            return true;
        return focus->client() != previous->client();
    }

    static void ensureKeyboardFocus(AgentState& agent, const SP<CWLSurfaceResource>& target, const std::vector<SP<CWLKeyboardResource>>& keyboards) {
        auto previous = agent.fallbackKeyboardSurface.lock();
        if (previous == target)
            return;
        if (syntheticFocus(previous, true)) {
            for (auto& old : keyboardsFor(previous->client()))
                old->sendLeave();
        }
        wl_array keys;
        wl_array_init(&keys);
        for (auto& keyboard : keyboards)
            keyboard->sendEnter(target, &keys);
        wl_array_release(&keys);
        agent.fallbackKeyboardSurface = target;
        sendMods(agent, keyboards);
    }

    template <typename Fn>
    static bool withPointer(AgentState& agent, const PHLWINDOW& window, const Vector2D& local, Fn&& fn, uint32_t& error) {
        auto target = surfaceFor(window);
        if (!target) {
            error = LUPA_ERR_BAD_WINDOW;
            return false;
        }
        auto pointers = pointersFor(target->client());
        if (pointers.empty()) {
            error = LUPA_ERR_NO_FOCUS;
            return false;
        }
        auto previous = agent.fallbackPointerSurface.lock();
        if (previous != target) {
            if (syntheticFocus(previous, false)) {
                for (auto& old : pointersFor(previous->client()))
                    old->sendLeave();
            }
            for (auto& pointer : pointers)
                pointer->sendEnter(target, local);
            agent.fallbackPointerSurface = target;
        }
        const uint32_t time = nowMs();
        for (auto& pointer : pointers)
            pointer->sendMotion(time, local);
        fn(pointers, time);
        for (auto& pointer : pointers)
            pointer->sendFrame();
        error = 0;
        return true;
    }

    template <typename Fn>
    static bool withKeyboard(AgentState& agent, const PHLWINDOW& window, Fn&& fn, uint32_t& error) {
        auto target = surfaceFor(window);
        if (!target) {
            error = LUPA_ERR_BAD_WINDOW;
            return false;
        }
        auto keyboards = keyboardsFor(target->client());
        if (keyboards.empty()) {
            error = LUPA_ERR_NO_FOCUS;
            return false;
        }
        ensureKeyboardFocus(agent, target, keyboards);
        fn(keyboards);
        error = 0;
        return true;
    }

    static void applyKeyOp(AgentState& agent, const std::vector<SP<CWLKeyboardResource>>& keyboards, const lupa_input_op& op) {
        const bool down = op.kind == LUPA_OP_KEY_DOWN;
        const uint32_t time = nowMs();
        for (auto& keyboard : keyboards)
            keyboard->sendKey(time, op.code, down ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED);
        if (down)
            agent.keysDown.insert(op.code);
        else
            agent.keysDown.erase(op.code);
        const bool modifier = op.code == 29 || op.code == 97 || op.code == 42 || op.code == 54 || op.code == 56 || op.code == 100 || op.code == 125 || op.code == 126;
        if (modifier) {
            if (down)
                agent.heldMods.insert(op.code);
            else
                agent.heldMods.erase(op.code);
            sendMods(agent, keyboards);
        }
    }

    static void restoreKeymap(const SP<CWLKeyboardResource>& keyboard) {
        auto real = g_pSeatManager ? g_pSeatManager->m_keyboard.lock() : SP<IKeyboard>{};
        if (real) {
            keyboard->sendKeymap(real);
            return;
        }
        const int fd = writeKeymapTextFd(g_keymapText);
        if (fd >= 0)
            keyboard->sendKeymap(makeShared<LupaTempKeyboard>(g_keymapText, fd));
    }

  public:
    int apply(AgentState& agent, PHLWINDOW window, const lupa_input_op& op, uint32_t& error) override {
        switch (op.kind) {
            case LUPA_OP_MOVE: {
                const Vector2D local{op.x, op.y};
                agent.cursor = local;
                return withPointer(agent, window, local, [&](const std::vector<SP<CWLPointerResource>>&, uint32_t) {}, error) ? 1 : 0;
            }
            case LUPA_OP_BUTTON_DOWN:
            case LUPA_OP_BUTTON_UP: {
                const bool down = op.kind == LUPA_OP_BUTTON_DOWN;
                const Vector2D local{op.x, op.y};
                agent.cursor = local;
                return withPointer(
                           agent, window, local,
                           [&](const std::vector<SP<CWLPointerResource>>& pointers, uint32_t time) {
                               for (auto& pointer : pointers)
                                   pointer->sendButton(time, op.code, down ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
                               if (down)
                                   agent.buttonsDown.insert(op.code);
                               else
                                   agent.buttonsDown.erase(op.code);
                           },
                           error)
                    ? 1
                    : 0;
            }
            case LUPA_OP_SCROLL: {
                const Vector2D local = agent.cursor;
                return withPointer(
                           agent, window, local,
                           [&](const std::vector<SP<CWLPointerResource>>& pointers, uint32_t time) {
                               for (auto& pointer : pointers) {
                                   if (op.y != 0.0f) {
                                       const int32_t discrete = static_cast<int32_t>(std::lround(op.y));
                                       pointer->sendAxisSource(WL_POINTER_AXIS_SOURCE_WHEEL);
                                       pointer->sendAxis(time, WL_POINTER_AXIS_VERTICAL_SCROLL, op.y);
                                       pointer->sendAxisDiscrete(WL_POINTER_AXIS_VERTICAL_SCROLL, discrete);
                                       pointer->sendAxisValue120(WL_POINTER_AXIS_VERTICAL_SCROLL, discrete * 120);
                                   }
                                   if (op.x != 0.0f) {
                                       const int32_t discrete = static_cast<int32_t>(std::lround(op.x));
                                       pointer->sendAxisSource(WL_POINTER_AXIS_SOURCE_WHEEL);
                                       pointer->sendAxis(time, WL_POINTER_AXIS_HORIZONTAL_SCROLL, op.x);
                                       pointer->sendAxisDiscrete(WL_POINTER_AXIS_HORIZONTAL_SCROLL, discrete);
                                       pointer->sendAxisValue120(WL_POINTER_AXIS_HORIZONTAL_SCROLL, discrete * 120);
                                   }
                               }
                           },
                           error)
                    ? 1
                    : 0;
            }
            case LUPA_OP_KEY_DOWN:
            case LUPA_OP_KEY_UP:
                return withKeyboard(agent, window, [&](const std::vector<SP<CWLKeyboardResource>>& keyboards) { applyKeyOp(agent, keyboards, op); }, error) ? 1 : 0;
            case LUPA_OP_TEXT: {
                std::string text(reinterpret_cast<const char*>(op.payload), op.reserved);
                return applyText(agent, window, op, text, error);
            }
            default:
                error = 0;
                return 1;
        }
    }

    int applyText(AgentState& agent, PHLWINDOW window, const lupa_input_op&, const std::string& text, uint32_t& error) override {
        auto target = surfaceFor(window);
        if (!target) {
            error = LUPA_ERR_BAD_WINDOW;
            return 0;
        }
        std::vector<TypingSegment> segments;
        if (!buildTypingSegments(text, segments, error))
            return 0;
        if (segments.empty()) {
            error = 0;
            return 1;
        }
        auto keyboards = keyboardsFor(target->client());
        if (keyboards.empty()) {
            error = LUPA_ERR_NO_FOCUS;
            return 0;
        }
        ensureKeyboardFocus(agent, target, keyboards);
        for (auto& segment : segments) {
            const int fd = writeKeymapTextFd(segment.keymap);
            if (fd < 0) {
                error = LUPA_ERR_UNMAPPABLE;
                return 0;
            }
            auto temp = makeShared<LupaTempKeyboard>(segment.keymap, fd);
            for (auto& keyboard : keyboards) {
                keyboard->sendKeymap(temp);
                keyboard->sendMods(0, 0, 0, 0);
            }
            const uint32_t time = nowMs();
            for (const uint32_t evdev : segment.evdev) {
                for (auto& keyboard : keyboards) {
                    keyboard->sendKey(time, evdev, WL_KEYBOARD_KEY_STATE_PRESSED);
                    keyboard->sendKey(time, evdev, WL_KEYBOARD_KEY_STATE_RELEASED);
                }
            }
            for (auto& keyboard : keyboards)
                restoreKeymap(keyboard);
            sendMods(agent, keyboards);
        }
        error = 0;
        return 1;
    }

    void releaseButtons(AgentState& agent, PHLWINDOW window) {
        auto target = surfaceFor(window);
        auto previous = agent.fallbackPointerSurface.lock();
        auto pointers = target ? pointersFor(target->client()) : std::vector<SP<CWLPointerResource>>{};
        if (pointers.empty() && previous)
            pointers = pointersFor(previous->client());
        if (!agent.buttonsDown.empty() && !pointers.empty()) {
            const uint32_t time = nowMs();
            for (auto& pointer : pointers) {
                for (const uint32_t button : agent.buttonsDown)
                    pointer->sendButton(time, button, WL_POINTER_BUTTON_STATE_RELEASED);
                pointer->sendFrame();
            }
        }
        if (syntheticFocus(previous, false)) {
            for (auto& pointer : pointers)
                pointer->sendLeave();
        }
        agent.fallbackPointerSurface.reset();
        agent.buttonsDown.clear();
    }

    void releaseKeys(AgentState& agent, PHLWINDOW window) {
        auto target = surfaceFor(window);
        auto previous = agent.fallbackKeyboardSurface.lock();
        auto keyboards = target ? keyboardsFor(target->client()) : std::vector<SP<CWLKeyboardResource>>{};
        if (keyboards.empty() && previous)
            keyboards = keyboardsFor(previous->client());
        std::set<uint32_t> keys = agent.keysDown;
        keys.insert(agent.heldMods.begin(), agent.heldMods.end());
        const auto globalFocus = g_pSeatManager ? g_pSeatManager->m_state.keyboardFocus.lock() : SP<CWLSurfaceResource>{};
        const auto realKeyboard = g_pSeatManager ? g_pSeatManager->m_keyboard.lock() : SP<IKeyboard>{};
        const bool restoreRealMods = globalFocus && previous && globalFocus->client() == previous->client() && realKeyboard;
        if (!keys.empty() && !keyboards.empty()) {
            const uint32_t time = nowMs();
            for (auto& keyboard : keyboards) {
                for (const uint32_t key : keys)
                    keyboard->sendKey(time, key, WL_KEYBOARD_KEY_STATE_RELEASED);
                if (restoreRealMods)
                    keyboard->sendMods(realKeyboard->m_modifiersState.depressed, realKeyboard->m_modifiersState.latched,
                                       realKeyboard->m_modifiersState.locked, realKeyboard->m_modifiersState.group);
                else
                    keyboard->sendMods(0, 0, 0, 0);
            }
        }
        if (syntheticFocus(previous, true)) {
            for (auto& keyboard : keyboards)
                keyboard->sendLeave();
        }
        agent.fallbackKeyboardSurface.reset();
        agent.keysDown.clear();
        agent.heldMods.clear();
        agent.modsDepressed = 0;
    }

    void releaseHeld(AgentState& agent, PHLWINDOW window) override {
        releaseButtons(agent, window);
        releaseKeys(agent, window);
    }
};

class MultiSeatInjector : public Injector {
  private:
    HandoverInjector m_fallback;

    static uint32_t nextSerial() {
        return wl_display_next_serial(g_pCompositor->m_wlDisplay);
    }

    static SP<CWLSurfaceResource> targetSurface(const PHLWINDOW& window) {
        if (!window || !window->mapped())
            return {};
        auto surface = window->getSolitaryResource();
        if (!surface || !surface->good())
            return {};
        return surface;
    }

    static Vector2D surfaceLocal(const PHLWINDOW& window, const SP<CWLSurfaceResource>& surface, float x, float y) {
        const CBox windowBox = window->getWindowMainSurfaceBox();
        auto wlSurface = Desktop::View::CWLSurface::fromResource(surface);
        if (wlSurface) {
            auto surfaceBox = wlSurface->getSurfaceBoxGlobal();
            if (surfaceBox)
                return {x + windowBox.x - surfaceBox->x, y + windowBox.y - surfaceBox->y};
        }
        return {x, y};
    }

    static bool hasPointerBinding(int seatIndex, wl_client* client) {
        for (auto& up : g_pointerResources) {
            auto& entry = *up;
            if (entry.dead || !entry.wl || !entry.wl->resource())
                continue;
            if (entry.index == seatIndex && entry.wl->client() == client)
                return true;
        }
        return false;
    }

    static bool hasKeyboardBinding(int seatIndex, wl_client* client) {
        for (auto& up : g_keyboardResources) {
            auto& entry = *up;
            if (entry.dead || !entry.wl || !entry.wl->resource())
                continue;
            if (entry.index == seatIndex && entry.wl->client() == client)
                return true;
        }
        return false;
    }

    static void collectPointers(int seatIndex, wl_client* client, std::vector<LupaPointerResource*>& out) {
        out.clear();
        for (auto& up : g_pointerResources) {
            auto& entry = *up;
            if (entry.dead || !entry.wl || !entry.wl->resource())
                continue;
            if (entry.index == seatIndex && entry.wl->client() == client)
                out.push_back(&entry);
        }
    }

    static void collectKeyboards(int seatIndex, wl_client* client, std::vector<LupaKeyboardResource*>& out) {
        out.clear();
        for (auto& up : g_keyboardResources) {
            auto& entry = *up;
            if (entry.dead || !entry.wl || !entry.wl->resource())
                continue;
            if (entry.index == seatIndex && entry.wl->client() == client)
                out.push_back(&entry);
        }
    }

    static void enterPointers(std::vector<LupaPointerResource*>& resources, const SP<CWLSurfaceResource>& surface, const Vector2D& local) {
        for (auto* entry : resources) {
            if (entry->focus != surface) {
                auto old = entry->focus.lock();
                if (old && old->good())
                    entry->wl->sendLeave(nextSerial(), old->getResource().get());
                entry->focus = surface;
                entry->wl->sendEnter(nextSerial(), surface->getResource().get(), wl_fixed_from_double(local.x), wl_fixed_from_double(local.y));
            }
        }
    }

    static void ensureAgentXkb(AgentState& agent) {
        if (agent.xkbState && agent.xkbGen == g_keymapGen)
            return;
        if (agent.xkbState) {
            xkb_state_unref(agent.xkbState);
            agent.xkbState = nullptr;
        }
        if (g_xkbKeymap)
            agent.xkbState = xkb_state_new(g_xkbKeymap);
        agent.xkbGen = g_keymapGen;
    }

    static void sendAgentMods(AgentState& agent, LupaKeyboardResource& entry) {
        uint32_t depressed = 0;
        uint32_t latched = 0;
        uint32_t locked = 0;
        uint32_t group = 0;
        if (agent.xkbState) {
            depressed = xkb_state_serialize_mods(agent.xkbState, XKB_STATE_MODS_DEPRESSED);
            latched = xkb_state_serialize_mods(agent.xkbState, XKB_STATE_MODS_LATCHED);
            locked = xkb_state_serialize_mods(agent.xkbState, XKB_STATE_MODS_LOCKED);
            group = xkb_state_serialize_layout(agent.xkbState, XKB_STATE_LAYOUT_EFFECTIVE);
        }
        agent.modsDepressed = depressed;
        entry.wl->sendModifiers(nextSerial(), depressed, latched, locked, group);
    }

    static void enterKeyboards(std::vector<LupaKeyboardResource*>& resources, AgentState& agent, const SP<CWLSurfaceResource>& surface) {
        ensureAgentXkb(agent);
        for (auto* entry : resources) {
            if (entry->focus != surface) {
                auto old = entry->focus.lock();
                if (old && old->good())
                    entry->wl->sendLeave(nextSerial(), old->getResource().get());
                entry->focus = surface;
                wl_array keys;
                wl_array_init(&keys);
                entry->wl->sendEnter(nextSerial(), surface->getResource().get(), &keys);
                wl_array_release(&keys);
            }
            sendAgentMods(agent, *entry);
        }
    }

    static void sendAgentKey(AgentState& agent, std::vector<LupaKeyboardResource*>& resources, uint32_t evdev, bool down, bool track) {
        ensureAgentXkb(agent);
        if (agent.xkbState)
            xkb_state_update_key(agent.xkbState, evdev + 8, down ? XKB_KEY_DOWN : XKB_KEY_UP);
        const uint32_t time = nowMs();
        for (auto* entry : resources) {
            entry->wl->sendKey(nextSerial(), time, evdev, down ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED);
            sendAgentMods(agent, *entry);
        }
        if (track) {
            if (down)
                agent.keysDown.insert(evdev);
            else
                agent.keysDown.erase(evdev);
            const bool modifier = evdev == 29 || evdev == 97 || evdev == 42 || evdev == 54 || evdev == 56 || evdev == 100 || evdev == 125 || evdev == 126;
            if (modifier) {
                if (down)
                    agent.heldMods.insert(evdev);
                else
                    agent.heldMods.erase(evdev);
            }
        }
    }

    bool applyPointer(AgentState& agent, const PHLWINDOW& window, const SP<CWLSurfaceResource>& surface, const lupa_input_op& op, uint32_t& error) {
        std::vector<LupaPointerResource*> resources;
        collectPointers(agent.seatIndex, surface->client(), resources);
        if (resources.empty()) {
            error = LUPA_ERR_BAD_WINDOW;
            return false;
        }
        Vector2D local = agent.cursor;
        if (op.kind == LUPA_OP_MOVE || op.kind == LUPA_OP_BUTTON_DOWN || op.kind == LUPA_OP_BUTTON_UP) {
            local = surfaceLocal(window, surface, op.x, op.y);
            agent.cursor = local;
        }
        const uint32_t time = nowMs();
        enterPointers(resources, surface, local);
        for (auto* entry : resources) {
            entry->wl->sendMotion(time, wl_fixed_from_double(local.x), wl_fixed_from_double(local.y));
            if (op.kind == LUPA_OP_BUTTON_DOWN || op.kind == LUPA_OP_BUTTON_UP) {
                const bool down = op.kind == LUPA_OP_BUTTON_DOWN;
                entry->wl->sendButton(nextSerial(), time, op.code, down ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
                if (down)
                    agent.buttonsDown.insert(op.code);
                else
                    agent.buttonsDown.erase(op.code);
            } else if (op.kind == LUPA_OP_SCROLL) {
                if (op.x != 0.0f || op.y != 0.0f) {
                    if (entry->wl->version() >= 5)
                        entry->wl->sendAxisSource(WL_POINTER_AXIS_SOURCE_WHEEL);
                    if (op.y != 0.0f)
                        entry->wl->sendAxis(time, WL_POINTER_AXIS_VERTICAL_SCROLL, wl_fixed_from_double(op.y));
                    if (op.x != 0.0f)
                        entry->wl->sendAxis(time, WL_POINTER_AXIS_HORIZONTAL_SCROLL, wl_fixed_from_double(op.x));
                }
            }
            if (entry->wl->version() >= 5)
                entry->wl->sendFrame();
        }
        error = 0;
        return true;
    }

    bool applyKeyboard(AgentState& agent, const PHLWINDOW& window, const SP<CWLSurfaceResource>& surface, const lupa_input_op& op, uint32_t& error) {
        (void)window;
        std::vector<LupaKeyboardResource*> resources;
        collectKeyboards(agent.seatIndex, surface->client(), resources);
        if (resources.empty()) {
            error = LUPA_ERR_BAD_WINDOW;
            return false;
        }
        ensureKeymap();
        enterKeyboards(resources, agent, surface);
        if (op.kind == LUPA_OP_KEY_DOWN || op.kind == LUPA_OP_KEY_UP) {
            sendAgentKey(agent, resources, op.code, op.kind == LUPA_OP_KEY_DOWN, true);
            error = 0;
            return true;
        }
        error = LUPA_ERR_BAD_KIND;
        return false;
    }

    int applyText(AgentState& agent, PHLWINDOW window, const lupa_input_op& op, const std::string& text, uint32_t& error) override {
        auto surface = targetSurface(window);
        if (!surface) {
            error = LUPA_ERR_BAD_WINDOW;
            return 0;
        }
        if (!hasKeyboardBinding(agent.seatIndex, surface->client())) {
            emitSimple(agent, LUPA_FB_FALLBACK, windowAddress(window), op.timestamp_ns, LUPA_FALLBACK_NO_KEYBOARD, op.kind, 0.0f, 0.0f);
            return m_fallback.applyText(agent, window, op, text, error) ? 1 : 0;
        }
        std::vector<LupaKeyboardResource*> resources;
        collectKeyboards(agent.seatIndex, surface->client(), resources);
        if (resources.empty()) {
            error = LUPA_ERR_BAD_WINDOW;
            return 0;
        }
        std::vector<TypingSegment> segments;
        if (!buildTypingSegments(text, segments, error))
            return 0;
        if (segments.empty()) {
            error = 0;
            return 1;
        }
        ensureKeymap();
        enterKeyboards(resources, agent, surface);
        for (auto& segment : segments) {
            const int fd = writeKeymapTextFd(segment.keymap);
            if (fd < 0) {
                error = LUPA_ERR_UNMAPPABLE;
                return 0;
            }
            const size_t size = segment.keymap.size() + 1;
            for (auto* entry : resources) {
                entry->wl->sendKeymap(WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fd, static_cast<uint32_t>(size));
                entry->wl->sendModifiers(nextSerial(), 0, 0, 0, 0);
            }
            close(fd);
            const uint32_t time = nowMs();
            for (const uint32_t evdev : segment.evdev) {
                for (auto* entry : resources) {
                    entry->wl->sendKey(nextSerial(), time, evdev, WL_KEYBOARD_KEY_STATE_PRESSED);
                    entry->wl->sendKey(nextSerial(), time, evdev, WL_KEYBOARD_KEY_STATE_RELEASED);
                }
            }
            for (auto* entry : resources) {
                entry->wl->sendKeymap(WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, g_keymapFd, static_cast<uint32_t>(g_keymapText.size() + 1));
                sendAgentMods(agent, *entry);
            }
        }
        error = 0;
        return 1;
    }

    void releasePointerBackground(AgentState& agent, const SP<CWLSurfaceResource>& surface, wl_client* client) {
        std::vector<LupaPointerResource*> resources;
        collectPointers(agent.seatIndex, client, resources);
        if (!agent.buttonsDown.empty()) {
            const uint32_t time = nowMs();
            for (auto* entry : resources) {
                if (entry->focus != surface)
                    continue;
                for (const uint32_t button : agent.buttonsDown)
                    entry->wl->sendButton(nextSerial(), time, button, WL_POINTER_BUTTON_STATE_RELEASED);
                if (entry->wl->version() >= 5)
                    entry->wl->sendFrame();
            }
        }
        for (auto* entry : resources) {
            auto old = entry->focus.lock();
            if (old && old->good())
                entry->wl->sendLeave(nextSerial(), old->getResource().get());
            entry->focus.reset();
        }
        agent.buttonsDown.clear();
    }

    void releaseKeyboardBackground(AgentState& agent, const SP<CWLSurfaceResource>& surface, wl_client* client) {
        std::vector<LupaKeyboardResource*> resources;
        collectKeyboards(agent.seatIndex, client, resources);
        std::set<uint32_t> keys = agent.keysDown;
        keys.insert(agent.heldMods.begin(), agent.heldMods.end());
        if (!keys.empty()) {
            ensureAgentXkb(agent);
            const uint32_t time = nowMs();
            for (auto* entry : resources) {
                if (entry->focus != surface)
                    continue;
                for (const uint32_t key : keys) {
                    if (agent.xkbState)
                        xkb_state_update_key(agent.xkbState, key + 8, XKB_KEY_UP);
                    entry->wl->sendKey(nextSerial(), time, key, WL_KEYBOARD_KEY_STATE_RELEASED);
                }
                sendAgentMods(agent, *entry);
            }
        }
        for (auto* entry : resources) {
            auto old = entry->focus.lock();
            if (old && old->good())
                entry->wl->sendLeave(nextSerial(), old->getResource().get());
            entry->focus.reset();
        }
        agent.keysDown.clear();
        agent.heldMods.clear();
        agent.modsDepressed = 0;
    }

  public:
    int apply(AgentState& agent, PHLWINDOW window, const lupa_input_op& op, uint32_t& error) override {
        if (op.kind != LUPA_OP_MOVE && op.kind != LUPA_OP_BUTTON_DOWN && op.kind != LUPA_OP_BUTTON_UP && op.kind != LUPA_OP_SCROLL && op.kind != LUPA_OP_KEY_DOWN &&
            op.kind != LUPA_OP_KEY_UP && op.kind != LUPA_OP_TEXT) {
            error = 0;
            return 1;
        }
        auto surface = targetSurface(window);
        if (!surface) {
            error = LUPA_ERR_BAD_WINDOW;
            return 0;
        }
        if (op.kind == LUPA_OP_TEXT) {
            std::string text(reinterpret_cast<const char*>(op.payload), op.reserved);
            return applyText(agent, window, op, text, error);
        }
        const bool pointerOp = op.kind == LUPA_OP_MOVE || op.kind == LUPA_OP_BUTTON_DOWN || op.kind == LUPA_OP_BUTTON_UP || op.kind == LUPA_OP_SCROLL;
        if (pointerOp) {
            if (!hasPointerBinding(agent.seatIndex, surface->client())) {
                emitSimple(agent, LUPA_FB_FALLBACK, windowAddress(window), op.timestamp_ns, LUPA_FALLBACK_NO_POINTER, op.kind, 0.0f, 0.0f);
                return m_fallback.apply(agent, window, op, error);
            }
            return applyPointer(agent, window, surface, op, error) ? 1 : 0;
        }
        if (!hasKeyboardBinding(agent.seatIndex, surface->client())) {
            emitSimple(agent, LUPA_FB_FALLBACK, windowAddress(window), op.timestamp_ns, LUPA_FALLBACK_NO_KEYBOARD, op.kind, 0.0f, 0.0f);
            return m_fallback.apply(agent, window, op, error);
        }
        return applyKeyboard(agent, window, surface, op, error) ? 1 : 0;
    }

    void releaseHeld(AgentState& agent, PHLWINDOW window) override {
        auto surface = targetSurface(window);
        wl_client* client = surface ? surface->client() : nullptr;
        if (client && hasPointerBinding(agent.seatIndex, client))
            releasePointerBackground(agent, surface, client);
        else
            m_fallback.releaseButtons(agent, window);
        if (client && hasKeyboardBinding(agent.seatIndex, client))
            releaseKeyboardBackground(agent, surface, client);
        else
            m_fallback.releaseKeys(agent, window);
    }
};

static std::unique_ptr<Injector> g_injector;

static uint32_t validateRecord(const AgentState& agent, const lupa_input_op& op, const PHLWINDOW& window, bool& hasWindow) {
    hasWindow = false;
    if (op.kind < LUPA_OP_MOVE || (op.kind > LUPA_OP_BARRIER && op.kind != LUPA_OP_CAPTURE))
        return LUPA_ERR_BAD_KIND;
    if (op.agent != agent.id)
        return LUPA_ERR_BAD_AGENT;
    if (!std::isfinite(op.x) || !std::isfinite(op.y))
        return LUPA_ERR_OUT_OF_RANGE;
    if (op.kind == LUPA_OP_MOVE || op.kind == LUPA_OP_BUTTON_DOWN || op.kind == LUPA_OP_BUTTON_UP || op.kind == LUPA_OP_KEY_DOWN || op.kind == LUPA_OP_KEY_UP ||
        op.kind == LUPA_OP_TEXT || op.kind == LUPA_OP_WAIT || op.kind == LUPA_OP_BARRIER) {
        hasWindow = true;
        if (!window || !window->mapped() || window->isHidden())
            return LUPA_ERR_BAD_WINDOW;
    }
    switch (op.kind) {
        case LUPA_OP_MOVE: {
            const CBox box = window->getWindowMainSurfaceBox();
            if (box.w <= 0 || box.h <= 0 || op.x < 0.0f || op.y < 0.0f || op.x > box.w || op.y > box.h)
                return LUPA_ERR_OUT_OF_RANGE;
            break;
        }
        case LUPA_OP_BUTTON_DOWN:
        case LUPA_OP_BUTTON_UP: {
            if (op.code < 0x110 || op.code > 0x117)
                return LUPA_ERR_OUT_OF_RANGE;
            const CBox box = window->getWindowMainSurfaceBox();
            if (box.w <= 0 || box.h <= 0 || op.x < 0.0f || op.y < 0.0f || op.x > box.w || op.y > box.h)
                return LUPA_ERR_OUT_OF_RANGE;
            break;
        }
        case LUPA_OP_SCROLL:
            if (std::fabs(op.x) > 10000.0f || std::fabs(op.y) > 10000.0f)
                return LUPA_ERR_OUT_OF_RANGE;
            break;
        case LUPA_OP_KEY_DOWN:
        case LUPA_OP_KEY_UP:
            if (op.code < 1 || op.code > 767)
                return LUPA_ERR_OUT_OF_RANGE;
            break;
        case LUPA_OP_TEXT:
            if (op.reserved > 24 || (op.flags & ~1u) != 0)
                return op.reserved > 24 ? LUPA_ERR_BAD_TEXT : LUPA_ERR_BAD_FLAGS;
            break;
        case LUPA_OP_WAIT:
            if (op.code > 3600000)
                return LUPA_ERR_OUT_OF_RANGE;
            break;
        case LUPA_OP_CAPTURE:
            if ((op.code & ~(LUPA_CAPTURE_FULL | LUPA_CAPTURE_THUMBNAIL)) != 0)
                return LUPA_ERR_BAD_FLAGS;
            break;
        default:
            break;
    }
    return 0;
}

static void releaseAgentTarget(AgentState& agent) {
    PHLWINDOW window = agent.targetWindow.lock();
    if (g_injector && window)
        g_injector->releaseHeld(agent, window);
    if (agent.capture && agent.targetAddr)
        removeCaptureTarget(agent, agent.targetAddr);
    agent.targetWindow.reset();
    agent.targetAddr = 0;
    agent.cursor = {0.0, 0.0};
    agent.pointerInside = false;
    agent.pasteBuffer.clear();
}

static void closeAgent(const std::shared_ptr<AgentState>& agent, bool defer);

static void processCommand(const std::shared_ptr<AgentState>& holder, const lupa_input_op& op) {
    AgentState& agent = *holder;
    if (agent.dead)
        return;
    auto   window = findWindow(op.window);
    bool   hasWindow = false;
    const uint32_t err = validateRecord(agent, op, window, hasWindow);
    if (err) {
        emitError(agent, op.window, op.timestamp_ns, err, op.kind);
        return;
    }
    if (op.kind == LUPA_OP_CAPTURE) {
        if (!agent.capture) {
            emitError(agent, op.window, op.timestamp_ns, LUPA_ERR_BAD_FLAGS, op.kind);
            return;
        }
        PHLWINDOW captureWindow = op.window ? window : (Desktop::focusState() ? Desktop::focusState()->window() : PHLWINDOW{});
        if (!captureWindow || !captureWindow->mapped() || captureWindow->isHidden()) {
            emitError(agent, op.window, op.timestamp_ns, LUPA_ERR_BAD_WINDOW, op.kind);
            return;
        }
        CaptureTarget* target = ensureCaptureTarget(agent, captureWindow);
        if (!target) {
            emitError(agent, op.window, op.timestamp_ns, LUPA_ERR_BAD_WINDOW, op.kind);
            return;
        }
        if (op.code & LUPA_CAPTURE_FULL) {
            target->needsFull = true;
            std::fill(target->dirtyTiles.begin(), target->dirtyTiles.end(), 1);
            target->pendingPtsNs = nowNs();
        }
        if (op.code & LUPA_CAPTURE_THUMBNAIL)
            target->thumbDue = true;
        scheduleCaptureFlush();
        emitSimple(agent, LUPA_FB_ACK, op.window, op.timestamp_ns, op.kind, 0, 0.0f, 0.0f);
        return;
    }
    if (hasWindow && op.window != agent.targetAddr) {
        releaseAgentTarget(agent);
        agent.targetWindow = window;
        agent.targetAddr = op.window;
    }
    if (hasWindow && agent.capture)
        ensureCaptureTarget(agent, window);
    if (op.kind == LUPA_OP_TEXT && (op.flags & 1u) != 0) {
        const uint32_t length = op.reserved;
        if (agent.pasteBuffer.size() + length > 65536) {
            emitError(agent, op.window, op.timestamp_ns, LUPA_ERR_BAD_TEXT, op.kind);
            return;
        }
        agent.pasteBuffer.append(reinterpret_cast<const char*>(op.payload), length);
        emitSimple(agent, LUPA_FB_ACK, op.window, op.timestamp_ns, op.kind, 0, static_cast<float>(agent.cursor.x), static_cast<float>(agent.cursor.y));
        return;
    }
    if (op.kind == LUPA_OP_TEXT && (op.flags & 1u) == 0) {
        std::string text(reinterpret_cast<const char*>(op.payload), op.reserved);
        uint32_t textError = 0;
        if (g_injector->applyText(agent, window, op, text, textError) == 0) {
            emitError(agent, op.window, op.timestamp_ns, textError ? textError : LUPA_ERR_BAD_TEXT, op.kind);
            return;
        }
        emitSimple(agent, LUPA_FB_ACK, op.window, op.timestamp_ns, op.kind, 0, static_cast<float>(agent.cursor.x), static_cast<float>(agent.cursor.y));
        return;
    }
    if (op.kind == LUPA_OP_BARRIER && !agent.pasteBuffer.empty()) {
        std::string pending = std::move(agent.pasteBuffer);
        agent.pasteBuffer.clear();
        uint32_t textError = 0;
        if (g_injector->applyText(agent, window, op, pending, textError) == 0) {
            emitError(agent, op.window, op.timestamp_ns, textError ? textError : LUPA_ERR_BAD_TEXT, op.kind);
            return;
        }
        emitSimple(agent, LUPA_FB_ACK, op.window, op.timestamp_ns, op.kind, 0, static_cast<float>(agent.cursor.x), static_cast<float>(agent.cursor.y));
        return;
    }
    if (op.kind == LUPA_OP_WAIT || op.kind == LUPA_OP_BARRIER) {
        emitSimple(agent, LUPA_FB_ACK, op.window, op.timestamp_ns, op.kind, 0, 0.0f, 0.0f);
        return;
    }
    uint32_t applyError = 0;
    const int applyResult = g_injector->apply(agent, window, op, applyError);
    if (applyResult == 0) {
        emitError(agent, op.window, op.timestamp_ns, applyError ? applyError : LUPA_ERR_BAD_KIND, op.kind);
        return;
    }
    if (applyResult == 2)
        return;
    emitSimple(agent, LUPA_FB_ACK, op.window, op.timestamp_ns, op.kind, 0, static_cast<float>(agent.cursor.x), static_cast<float>(agent.cursor.y));
}

static void drainCommands(const std::shared_ptr<AgentState>& holder) {
    lupa_input_op op{};
    while (!holder->dead && ringPop(holder->cmdRing, &op)) {
        processCommand(holder, op);
        op = lupa_input_op{};
    }
}

static std::string g_listenPath;

static void cleanupAgentResources(const std::shared_ptr<AgentState>& agent);

static void removeAgentSources(AgentState& agent) {
    if (agent.sockSource) {
        wl_event_source_remove(agent.sockSource);
        agent.sockSource = nullptr;
    }
    if (agent.cmdSource) {
        wl_event_source_remove(agent.cmdSource);
        agent.cmdSource = nullptr;
    }
}

static void closeAgent(const std::shared_ptr<AgentState>& agent, bool defer) {
    if (!agent || agent->dead)
        return;
    agent->dead = true;
    releaseAgentTarget(*agent);
    removeAgentSources(*agent);
    if (defer && g_pEventLoopManager) {
        g_pEventLoopManager->doLater([agent]() { cleanupAgentResources(agent); });
    } else {
        cleanupAgentResources(agent);
    }
}

static void cleanupAgentResources(const std::shared_ptr<AgentState>& agent) {
    if (!agent)
        return;
    removeAgentSources(*agent);
    clearCaptureTargets(*agent);
    unmapRing(agent->cmdRing);
    unmapRing(agent->fbRing);
    unmapRing(agent->mediaRing);
    unmapPool(agent->pool);
    if (agent->mediaEvtFd >= 0) {
        close(agent->mediaEvtFd);
        agent->mediaEvtFd = -1;
    }
    if (agent->xkbState) {
        xkb_state_unref(agent->xkbState);
        agent->xkbState = nullptr;
    }
    if (agent->sockFd >= 0) {
        close(agent->sockFd);
        agent->sockFd = -1;
    }
    if (agent->cmdEvtFd >= 0) {
        close(agent->cmdEvtFd);
        agent->cmdEvtFd = -1;
    }
    if (agent->fbEvtFd >= 0) {
        close(agent->fbEvtFd);
        agent->fbEvtFd = -1;
    }
    g_agents.erase(std::remove_if(g_agents.begin(), g_agents.end(), [&](const std::shared_ptr<AgentState>& item) { return item == agent; }), g_agents.end());
}

static std::shared_ptr<AgentState> sharedAgentFor(AgentState* raw) {
    for (auto& agent : g_agents) {
        if (agent.get() == raw)
            return agent;
    }
    return {};
}

static int onAgentSocketEvent(int fd, uint32_t mask, void* data) {
    auto* raw = static_cast<AgentState*>(data);
    if (!raw || raw->dead)
        return 0;
    char buffer[64];
    for (;;) {
        const ssize_t got = recv(fd, buffer, sizeof(buffer), MSG_DONTWAIT);
        if (got == 0) {
            closeAgent(sharedAgentFor(raw), true);
            return 0;
        }
        if (got < 0) {
            if (errno == EAGAIN || errno == EINTR)
                break;
            closeAgent(sharedAgentFor(raw), true);
            return 0;
        }
    }
    if (mask & (WL_EVENT_ERROR | WL_EVENT_HANGUP)) {
        closeAgent(sharedAgentFor(raw), true);
    }
    return 0;
}

static int onAgentCmdEvent(int fd, uint32_t mask, void* data) {
    (void)mask;
    auto* raw = static_cast<AgentState*>(data);
    if (!raw || raw->dead)
        return 0;
    uint64_t value = 0;
    while (read(fd, &value, sizeof(value)) > 0) {
    }
    auto holder = sharedAgentFor(raw);
    if (holder)
        drainCommands(holder);
    return 0;
}

static void setupAgentWaiters(const std::shared_ptr<AgentState>& agent) {
    if (!g_pCompositor || !g_pCompositor->m_wlEventLoop)
        return;
    agent->sockSource = wl_event_loop_add_fd(g_pCompositor->m_wlEventLoop, agent->sockFd, WL_EVENT_READABLE, onAgentSocketEvent, agent.get());
    agent->cmdSource = wl_event_loop_add_fd(g_pCompositor->m_wlEventLoop, agent->cmdEvtFd, WL_EVENT_READABLE, onAgentCmdEvent, agent.get());
}

static bool validateHello(const lupa_hello& hello, int& errorStatus) {
    errorStatus = 0;
    if (hello.magic != LUPA_SOCK_MAGIC || hello.version != LUPA_SOCK_VERSION) {
        errorStatus = 1;
        return false;
    }
    if (hello.agent == 0 || hello.agent == 0xffff) {
        errorStatus = 2;
        return false;
    }
    if ((hello.reserved & ~LUPA_HELLO_FLAG_CAPTURE) != 0) {
        errorStatus = 4;
        return false;
    }
    for (const auto& existing : g_agents) {
        if (existing && !existing->dead && existing->id == hello.agent) {
            errorStatus = 3;
            return false;
        }
    }
    return true;
}

static void rejectHello(int sockFd, const lupa_hello& hello, const int* fds, int fdCount) {
    lupa_hello_ack ack{};
    ack.magic = LUPA_SOCK_MAGIC;
    ack.version = LUPA_SOCK_VERSION;
    ack.agent = hello.agent;
    ack.ok = 0;
    const ssize_t ignored = send(sockFd, &ack, sizeof(ack), MSG_NOSIGNAL);
    (void)ignored;
    for (int i = 0; i < fdCount && i < 7; ++i)
        if (fds[i] >= 0)
            close(fds[i]);
    if (fdCount > 7) {
        for (int i = 7; i < fdCount; ++i)
            (void)i;
    }
    close(sockFd);
}

static void acceptAgent(int sockFd, const lupa_hello& hello, const int* fds, int fdCount, bool& okOut) {
    okOut = false;
    int errorStatus = 0;
    const bool capture = (hello.reserved & LUPA_HELLO_FLAG_CAPTURE) != 0;
    if (!validateHello(hello, errorStatus) || fdCount != (capture ? 7 : 4)) {
        rejectHello(sockFd, hello, fds, fdCount);
        return;
    }
    auto agent = std::make_shared<AgentState>();
    agent->id = hello.agent;
    agent->color = hello.color;
    agent->self = agent;
    agent->capture = capture;
    agent->seatIndex = g_seatCount > 0 ? (static_cast<int>(hello.agent) - 1) % g_seatCount : 0;
    agent->sockFd = sockFd;
    bool cmdOk = mapRing(fds[0], false, agent->cmdRing);
    bool fbOk = mapRing(fds[2], true, agent->fbRing);
    bool poolOk = true;
    bool mediaOk = true;
    if (capture) {
        poolOk = mapPool(fds[4], agent->pool);
        mediaOk = mapRing(fds[5], true, agent->mediaRing);
    }
    if (!cmdOk || !fbOk || !poolOk || !mediaOk) {
        if (!cmdOk)
            close(fds[0]);
        if (!fbOk)
            close(fds[2]);
        if (cmdOk)
            unmapRing(agent->cmdRing);
        if (fbOk)
            unmapRing(agent->fbRing);
        close(fds[1]);
        close(fds[3]);
        if (capture) {
            if (!poolOk)
                close(fds[4]);
            if (poolOk)
                unmapPool(agent->pool);
            if (!mediaOk)
                close(fds[5]);
            if (mediaOk)
                unmapRing(agent->mediaRing);
            if (fds[6] >= 0)
                close(fds[6]);
        }
        rejectHello(sockFd, hello, fds, 0);
        return;
    }
    agent->cmdEvtFd = fds[1];
    agent->fbEvtFd = fds[3];
    if (capture)
        agent->mediaEvtFd = fds[6];
    lupa_hello_ack ack{};
    ack.magic = LUPA_SOCK_MAGIC;
    ack.version = LUPA_SOCK_VERSION;
    ack.agent = hello.agent;
    ack.ok = 1;
    const ssize_t ignored = send(sockFd, &ack, sizeof(ack), MSG_NOSIGNAL);
    (void)ignored;
    g_agents.push_back(agent);
    setupAgentWaiters(agent);
    okOut = true;
}

struct PendingClient {
    int              fd = -1;
    wl_event_source* source = nullptr;
    bool             done = false;
};

static std::vector<std::shared_ptr<PendingClient>> g_pending;

static ssize_t receiveHello(int fd, lupa_hello& hello, int fds[7], int& fdCount) {
    for (int i = 0; i < 7; ++i)
        fds[i] = -1;
    fdCount = 0;
    char buffer[sizeof(lupa_hello)];
    char control[CMSG_SPACE(7 * sizeof(int))];
    memset(&hello, 0, sizeof(hello));
    memset(control, 0, sizeof(control));
    struct msghdr msg{};
    struct iovec iov{};
    iov.iov_base = buffer;
    iov.iov_len = sizeof(buffer);
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control;
    msg.msg_controllen = sizeof(control);
    const ssize_t got = recvmsg(fd, &msg, MSG_DONTWAIT | MSG_CMSG_CLOEXEC);
    if (got < 0) {
        if (errno == EAGAIN || errno == EINTR)
            return 0;
        return -1;
    }
    if (got == 0)
        return -1;
    if (got != static_cast<ssize_t>(sizeof(lupa_hello))) {
        for (struct cmsghdr* cmsg = CMSG_FIRSTHDR(&msg); cmsg; cmsg = CMSG_NXTHDR(&msg, cmsg)) {
            if (cmsg->cmsg_level == SOL_SOCKET && cmsg->cmsg_type == SCM_RIGHTS) {
                const size_t count = (cmsg->cmsg_len - CMSG_LEN(0)) / sizeof(int);
                const int* received = reinterpret_cast<const int*>(CMSG_DATA(cmsg));
                for (size_t i = 0; i < count; ++i)
                    close(received[i]);
            }
        }
        return -1;
    }
    memcpy(&hello, buffer, sizeof(hello));
    int countFound = 0;
    for (struct cmsghdr* cmsg = CMSG_FIRSTHDR(&msg); cmsg; cmsg = CMSG_NXTHDR(&msg, cmsg)) {
        if (cmsg->cmsg_level == SOL_SOCKET && cmsg->cmsg_type == SCM_RIGHTS) {
            const size_t count = (cmsg->cmsg_len - CMSG_LEN(0)) / sizeof(int);
            const int* received = reinterpret_cast<const int*>(CMSG_DATA(cmsg));
            for (size_t i = 0; i < count; ++i) {
                if (countFound < 7)
                    fds[countFound] = received[i];
                else
                    close(received[i]);
                ++countFound;
            }
        }
    }
    fdCount = countFound;
    if (countFound < 4 || countFound > 7) {
        const int closable = std::min(countFound, 7);
        for (int i = 0; i < closable; ++i)
            if (fds[i] >= 0)
                close(fds[i]);
        return -1;
    }
    return 1;
}

static std::shared_ptr<PendingClient> sharedPendingFor(PendingClient* raw) {
    for (auto& pending : g_pending) {
        if (pending.get() == raw)
            return pending;
    }
    return {};
}

static void processPending(const std::shared_ptr<PendingClient>& pending) {
    if (!pending || pending->done)
        return;
    lupa_hello hello{};
    int fds[7];
    int fdCount = 0;
    const ssize_t result = receiveHello(pending->fd, hello, fds, fdCount);
    if (result == 0)
        return;
    pending->done = true;
    if (pending->source) {
        wl_event_source_remove(pending->source);
        pending->source = nullptr;
    }
    if (result < 0) {
        int fd = pending->fd;
        pending->fd = -1;
        close(fd);
    } else {
        bool ok = false;
        int sockFd = pending->fd;
        pending->fd = -1;
        acceptAgent(sockFd, hello, fds, fdCount, ok);
    }
    g_pending.erase(std::remove_if(g_pending.begin(), g_pending.end(), [&](const std::shared_ptr<PendingClient>& item) { return item == pending; }), g_pending.end());
}

static int onPendingEvent(int fd, uint32_t mask, void* data) {
    (void)mask;
    auto* raw = static_cast<PendingClient*>(data);
    if (!raw)
        return 0;
    auto pending = sharedPendingFor(raw);
    if (!pending)
        return 0;
    processPending(pending);
    (void)fd;
    return 0;
}

static int onListenerEvent(int fd, uint32_t mask, void* data) {
    (void)mask;
    (void)data;
    if (g_listenFd < 0)
        return 0;
    for (;;) {
        struct sockaddr_un addr{};
        socklen_t len = sizeof(addr);
        const int clientFd = accept4(g_listenFd, reinterpret_cast<struct sockaddr*>(&addr), &len, SOCK_NONBLOCK | SOCK_CLOEXEC);
        if (clientFd < 0) {
            if (errno == EAGAIN || errno == EWOULDBLOCK)
                break;
            if (errno == EINTR)
                continue;
            break;
        }
        lupa_hello hello{};
        int fds[7];
        int fdCount = 0;
        const ssize_t result = receiveHello(clientFd, hello, fds, fdCount);
        if (result > 0) {
            bool ok = false;
            acceptAgent(clientFd, hello, fds, fdCount, ok);
            continue;
        }
        if (result < 0) {
            close(clientFd);
            continue;
        }
        auto pending = std::make_shared<PendingClient>();
        pending->fd = clientFd;
        pending->source = wl_event_loop_add_fd(g_pCompositor->m_wlEventLoop, clientFd, WL_EVENT_READABLE, onPendingEvent, pending.get());
        if (!pending->source) {
            close(clientFd);
            pending->fd = -1;
            continue;
        }
        g_pending.push_back(pending);
    }
    return 0;
}

static void onPhysicalMove(Vector2D pos, Event::SCallbackInfo&) {
    writePosition(pos.x, pos.y);
    lupa_feedback rec{};
    rec.kind = LUPA_FB_PHYS_MOVE;
    rec.timestamp_ns = nowNs();
    rec.x = static_cast<float>(pos.x);
    rec.y = static_cast<float>(pos.y);
    broadcastFeedback(rec);
    for (auto& agent : g_agents) {
        if (!agent || agent->dead || !agent->targetAddr)
            continue;
        PHLWINDOW window = agent->targetWindow.lock();
        if (!window)
            continue;
        const CBox box = window->getWindowMainSurfaceBox();
        const bool inside = pos.x >= box.x && pos.x < box.x + box.w && pos.y >= box.y && pos.y < box.y + box.h;
        if (inside && !agent->pointerInside) {
            lupa_feedback touched{};
            touched.kind = LUPA_FB_USER_TOUCHED;
            touched.window = agent->targetAddr;
            touched.timestamp_ns = rec.timestamp_ns;
            touched.x = rec.x;
            touched.y = rec.y;
            emitFeedback(*agent, touched);
        }
        agent->pointerInside = inside;
    }
}

static void onPhysicalButton(IPointer::SButtonEvent event, Event::SCallbackInfo&) {
    lupa_feedback rec{};
    rec.kind = LUPA_FB_PHYS_BUTTON;
    rec.timestamp_ns = nowNs();
    rec.code = event.button;
    rec.flags = event.state == WL_POINTER_BUTTON_STATE_PRESSED ? 1 : 0;
    const Vector2D mouse = g_pInputManager ? g_pInputManager->getMouseCoordsInternal() : Vector2D{0.0, 0.0};
    rec.x = static_cast<float>(mouse.x);
    rec.y = static_cast<float>(mouse.y);
    broadcastFeedback(rec);
    if (event.state != WL_POINTER_BUTTON_STATE_PRESSED)
        return;
    for (auto& agent : g_agents) {
        if (!agent || agent->dead || !agent->targetAddr)
            continue;
        PHLWINDOW window = agent->targetWindow.lock();
        if (!window)
            continue;
        const CBox box = window->getWindowMainSurfaceBox();
        const bool inside = mouse.x >= box.x && mouse.x < box.x + box.w && mouse.y >= box.y && mouse.y < box.y + box.h;
        if (inside) {
            lupa_feedback touched{};
            touched.kind = LUPA_FB_USER_TOUCHED;
            touched.window = agent->targetAddr;
            touched.timestamp_ns = rec.timestamp_ns;
            touched.x = rec.x;
            touched.y = rec.y;
            emitFeedback(*agent, touched);
        }
    }
}

static void onPhysicalAxis(IPointer::SAxisEvent event, Event::SCallbackInfo&) {
    lupa_feedback rec{};
    rec.kind = LUPA_FB_PHYS_AXIS;
    rec.timestamp_ns = nowNs();
    rec.code = static_cast<uint32_t>(event.axis);
    rec.x = static_cast<float>(event.delta);
    rec.y = static_cast<float>(event.deltaDiscrete);
    broadcastFeedback(rec);
}

static void stopAllAgents();

static void onPhysicalKey(IKeyboard::SKeyEvent event, Event::SCallbackInfo&) {
    lupa_feedback rec{};
    rec.kind = LUPA_FB_PHYS_KEY;
    rec.timestamp_ns = nowNs();
    rec.code = event.keycode;
    rec.flags = event.state == WL_KEYBOARD_KEY_STATE_PRESSED ? 1 : 0;
    broadcastFeedback(rec);
    if (event.keycode == 1) {
        if (event.state == WL_KEYBOARD_KEY_STATE_PRESSED) {
            if (!g_escDown) {
                g_escDown = true;
                if (g_doubleEscMs > 0) {
                    const uint64_t now = nowNs();
                    if (g_lastEscValid && now >= g_lastEscNs && now - g_lastEscNs <= static_cast<uint64_t>(g_doubleEscMs) * 1000000ULL) {
                        g_lastEscValid = false;
                        stopAllAgents();
                    } else {
                        g_lastEscValid = true;
                        g_lastEscNs = now;
                    }
                }
            }
        } else {
            g_escDown = false;
        }
    } else if (event.state == WL_KEYBOARD_KEY_STATE_PRESSED) {
        g_lastEscValid = false;
    }
}

static void onKeyboardFocus(SP<CWLSurfaceResource> surface) {
    uint64_t address = 0;
    if (surface) {
        auto wlSurface = Desktop::View::CWLSurface::fromResource(surface);
        if (wlSurface) {
            auto view = wlSurface->view();
            if (view) {
                auto window = Desktop::View::CWindow::fromView(view);
                if (window)
                    address = windowAddress(window);
            }
        }
    }
    lupa_feedback rec{};
    rec.kind = LUPA_FB_PHYS_FOCUS;
    rec.timestamp_ns = nowNs();
    rec.window = address;
    broadcastFeedback(rec);
    if (!address)
        return;
    for (auto& agent : g_agents) {
        if (!agent || agent->dead || agent->targetAddr != address)
            continue;
        lupa_feedback touched{};
        touched.kind = LUPA_FB_USER_TOUCHED;
        touched.window = address;
        touched.timestamp_ns = rec.timestamp_ns;
        emitFeedback(*agent, touched);
    }
}

static void onWindowClosed(PHLWINDOW window) {
    if (!window)
        return;
    const uint64_t address = windowAddress(window);
    removeCaptureTargetsForWindow(address);
    for (auto& agent : g_agents) {
        if (!agent || agent->dead || agent->targetAddr != address)
            continue;
        if (g_injector)
            g_injector->releaseHeld(*agent, window);
        agent->targetWindow.reset();
        agent->targetAddr = 0;
        agent->cursor = {0.0, 0.0};
        agent->pointerInside = false;
        agent->pasteBuffer.clear();
    }
}

static void onWindowDestroyed(PHLWINDOWREF windowRef) {
    if (!windowRef)
        return;
    auto window = windowRef.lock();
    const uint64_t address = window ? windowAddress(window) : 0;
    if (address)
        removeCaptureTargetsForWindow(address);
    for (auto& agent : g_agents) {
        if (!agent || agent->dead)
            continue;
        if (address && agent->targetAddr != address)
            continue;
        if (!address && !agent->targetWindow.expired())
            continue;
        if (g_injector && window)
            g_injector->releaseHeld(*agent, window);
        else {
            agent->keysDown.clear();
            agent->heldMods.clear();
            agent->buttonsDown.clear();
            agent->modsDepressed = 0;
        }
        agent->targetWindow.reset();
        agent->targetAddr = 0;
        agent->cursor = {0.0, 0.0};
        agent->pointerInside = false;
        agent->pasteBuffer.clear();
    }
}

static void stopAllAgents() {
    for (auto& agent : g_agents) {
        if (!agent || agent->dead)
            continue;
        PHLWINDOW window = agent->targetWindow.lock();
        if (g_injector && window)
            g_injector->releaseHeld(*agent, window);
        emitSimple(*agent, LUPA_FB_CONTROL, agent->targetAddr, 0, LUPA_CTRL_STOP, 0, 0.0f, 0.0f);
    }
}

static SDispatchResult dispatchStop(const std::string&) {
    stopAllAgents();
    return {.passEvent = false, .success = true, .requestRelease = false, .error = ""};
}

static SDispatchResult dispatchKill(const std::string&) {
    for (auto& agent : g_agents) {
        if (!agent || agent->dead)
            continue;
        releaseAgentTarget(*agent);
        clearCaptureTargets(*agent);
        emitSimple(*agent, LUPA_FB_CONTROL, 0, 0, LUPA_CTRL_KILL, 0, 0.0f, 0.0f);
    }
    return {.passEvent = false, .success = true, .requestRelease = false, .error = ""};
}

APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    g_handle = handle;
    const std::string HASH = __hyprland_api_get_hash();
    const std::string CLIENT_HASH = __hyprland_api_get_client_hash();
    if (HASH != CLIENT_HASH) {
        HyprlandAPI::addNotification(g_handle, "[lupa] Version mismatch between plugin headers and running Hyprland", CHyprColor{1.0, 0.2, 0.2, 1.0}, 5000);
        return {};
    }
    g_seatCountValue = makeShared<Config::Values::CIntValue>("plugin:lupa:seats", "Number of independent lupa agent seats", 4,
                                                             Config::Values::SIntValueOptions{.min = 1, .max = 8});
    g_captureScaleValue = makeShared<Config::Values::CFloatValue>("plugin:lupa:capture_scale", "Capture downscale factor", LUPA_CAPTURE_SCALE_DEFAULT,
                                                                  Config::Values::SFloatValueOptions{.min = 0.1F, .max = 1.0F});
    g_thumbnailMsValue = makeShared<Config::Values::CIntValue>("plugin:lupa:thumbnail_ms", "Full-window thumbnail interval in ms", LUPA_THUMBNAIL_MS_DEFAULT,
                                                               Config::Values::SIntValueOptions{.min = 100, .max = 600000});
    g_doubleEscMsValue = makeShared<Config::Values::CIntValue>("plugin:lupa:double_esc_ms", "Double-Esc stop window in ms (0 disables)", LUPA_DOUBLE_ESC_MS_DEFAULT,
                                                               Config::Values::SIntValueOptions{.min = 0, .max = 5000});
    HyprlandAPI::addConfigValueV2(g_handle, g_seatCountValue);
    HyprlandAPI::addConfigValueV2(g_handle, g_captureScaleValue);
    HyprlandAPI::addConfigValueV2(g_handle, g_thumbnailMsValue);
    HyprlandAPI::addConfigValueV2(g_handle, g_doubleEscMsValue);
    HyprlandAPI::reloadConfig();
    g_seatCount = std::clamp<int>(g_seatCountValue->value(), 1, 8);
    g_captureScale = std::clamp<float>(g_captureScaleValue->value(), 0.1F, 1.0F);
    g_thumbIntervalMs = std::clamp<int>(g_thumbnailMsValue->value(), 100, 600000);
    g_doubleEscMs = std::clamp<int>(g_doubleEscMsValue->value(), 0, 5000);
    g_lastEscValid = false;
    g_lastEscNs = 0;
    g_escDown = false;
    ensureKeymap();
    if (g_pCompositor && g_pCompositor->m_wlDisplay) {
        for (int index = 0; index < g_seatCount; ++index) {
            auto info = std::make_unique<SeatGlobalInfo>();
            info->index = index;
            info->name = "lupa-" + std::to_string(index + 1);
            SeatGlobalInfo* rawInfo = info.get();
            g_seatGlobalInfos.push_back(std::move(info));
            wl_global* global = wl_global_create(g_pCompositor->m_wlDisplay, &wl_seat_interface, 9, rawInfo, bindAgentSeat);
            if (global)
                g_wlGlobals.push_back(global);
        }
    }
    g_injector = std::make_unique<MultiSeatInjector>();
    g_grabHook = installHook("_ZN17CXDGShellProtocol14addOrStartGrabEN9Hyprutils6Memory14CSharedPointerI17CXDGPopupResourceEE",
                             reinterpret_cast<void*>(&guardedAddOrStartGrab));
    g_dragHook = installHook(
        "_ZN21CWLDataDeviceProtocol12initiateDragEN9Hyprutils6Memory12CWeakPointerI21CWLDataSourceResourceEENS1_14CSharedPointerI18CWLSurfaceResourceEES7_",
        reinterpret_cast<void*>(&guardedInitiateDrag));
    if (!g_grabHook || !g_dragHook) {
        if (g_grabHook) {
            HyprlandAPI::removeFunctionHook(g_handle, g_grabHook);
            g_grabHook = nullptr;
        }
        if (g_dragHook) {
            HyprlandAPI::removeFunctionHook(g_handle, g_dragHook);
            g_dragHook = nullptr;
        }
    }
    openFifo();

    g_tickListener = Event::bus()->m_events.tick.listen([]() { openFifo(); });
    g_moveListener = Event::bus()->m_events.input.mouse.move.listen([](Vector2D pos, Event::SCallbackInfo& info) { onPhysicalMove(pos, info); });
    g_buttonListener = Event::bus()->m_events.input.mouse.button.listen([](IPointer::SButtonEvent event, Event::SCallbackInfo& info) { onPhysicalButton(event, info); });
    g_axisListener = Event::bus()->m_events.input.mouse.axis.listen([](IPointer::SAxisEvent event, Event::SCallbackInfo& info) { onPhysicalAxis(event, info); });
    g_keyListener = Event::bus()->m_events.input.keyboard.key.listen([](IKeyboard::SKeyEvent event, Event::SCallbackInfo& info) { onPhysicalKey(event, info); });
    g_focusListener = Event::bus()->m_events.input.keyboard.focus.listen([](SP<CWLSurfaceResource> surface) { onKeyboardFocus(surface); });
    g_closeListener = Event::bus()->m_events.window.close.listen([](PHLWINDOW window) { onWindowClosed(window); });
    g_destroyListener = Event::bus()->m_events.window.destroy.listen([](PHLWINDOWREF window) { onWindowDestroyed(window); });
    g_exitListener = Event::bus()->m_events.exit.listen([]() { closeFifo(); });

    g_listenPath = instanceDir() + "/lupa.sock";
    unlink(g_listenPath.c_str());
    const int listenFd = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (listenFd >= 0) {
        struct sockaddr_un addr{};
        addr.sun_family = AF_UNIX;
        if (g_listenPath.size() < sizeof(addr.sun_path)) {
            strncpy(addr.sun_path, g_listenPath.c_str(), sizeof(addr.sun_path) - 1);
            if (bind(listenFd, reinterpret_cast<struct sockaddr*>(&addr), sizeof(addr)) == 0) {
                chmod(g_listenPath.c_str(), 0600);
                if (listen(listenFd, 16) == 0 && g_pCompositor && g_pCompositor->m_wlEventLoop) {
                    g_listenSource = wl_event_loop_add_fd(g_pCompositor->m_wlEventLoop, listenFd, WL_EVENT_READABLE, onListenerEvent, nullptr);
                    if (g_listenSource) {
                        g_listenFd = listenFd;
                    } else {
                        close(listenFd);
                    }
                } else {
                    close(listenFd);
                }
            } else {
                close(listenFd);
            }
        } else {
            close(listenFd);
        }
    }
    if (g_listenFd < 0)
        HyprlandAPI::addNotification(g_handle, "[lupa] Failed to open control socket", CHyprColor{1.0, 0.2, 0.2, 1.0}, 5000);

    HyprlandAPI::addDispatcherV2(g_handle, "lupa:stop", dispatchStop);
    HyprlandAPI::addDispatcherV2(g_handle, "lupa:kill", dispatchKill);

    return {.name = "lupa", .description = "Per-agent input injection over shared-memory rings", .author = "gabriel", .version = "0.1.0"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    g_lastEscValid = false;
    g_lastEscNs = 0;
    g_escDown = false;
    g_renderStageListener.reset();
    if (g_thumbTimer) {
        wl_event_source_remove(g_thumbTimer);
        g_thumbTimer = nullptr;
    }
    if (Render::GL::g_pHyprOpenGL)
        Render::GL::g_pHyprOpenGL->makeEGLCurrent();
    for (auto& batch : g_pendingCaptures) {
        if (!batch)
            continue;
        if (batch->timer) {
            wl_event_source_remove(batch->timer);
            batch->timer = nullptr;
        }
        auto agent = batch->agent.lock();
        if (agent && !agent->dead && agent->pool.base) {
            for (const auto& job : batch->jobs)
                poolCancel(agent->pool, job.slot, job.seq);
        }
        if (batch->pbo)
            glDeleteBuffers(1, &batch->pbo);
        if (batch->sync)
            glDeleteSync(batch->sync);
    }
    g_pendingCaptures.clear();
    g_captureTargetCount = 0;
    for (auto& agent : g_agents) {
        if (agent)
            agent->dead = true;
        if (agent)
            releaseAgentTarget(*agent);
    }
    auto agentsCopy = g_agents;
    for (auto& agent : agentsCopy)
        cleanupAgentResources(agent);
    g_agents.clear();
    auto pendingCopy = g_pending;
    for (auto& pending : pendingCopy) {
        if (!pending)
            continue;
        if (pending->source) {
            wl_event_source_remove(pending->source);
            pending->source = nullptr;
        }
        if (pending->fd >= 0) {
            close(pending->fd);
            pending->fd = -1;
        }
    }
    g_pending.clear();
    if (g_listenSource) {
        wl_event_source_remove(g_listenSource);
        g_listenSource = nullptr;
    }
    if (g_listenFd >= 0) {
        close(g_listenFd);
        g_listenFd = -1;
    }
    if (!g_listenPath.empty())
        unlink(g_listenPath.c_str());
    for (auto& entry : g_seatResources) {
        if (entry && entry->wl && entry->wl->resource() && !entry->dead) {
            entry->wl->sendCapabilities(static_cast<wl_seat_capability>(0));
            entry->dead = true;
        }
    }
    for (auto& entry : g_pointerResources)
        if (entry)
            entry->dead = true;
    for (auto& entry : g_keyboardResources)
        if (entry)
            entry->dead = true;
    for (wl_global* global : g_wlGlobals) {
        if (global)
            wl_global_destroy(global);
    }
    g_wlGlobals.clear();
    if (g_xkbKeymap) {
        xkb_keymap_unref(g_xkbKeymap);
        g_xkbKeymap = nullptr;
    }
    if (g_xkbContext) {
        xkb_context_unref(g_xkbContext);
        g_xkbContext = nullptr;
    }
    for (int fd : g_keymapFds) {
        if (fd >= 0)
            close(fd);
    }
    g_keymapFds.clear();
    g_keymapFd = -1;
    g_keymapText.clear();
    g_keymapSource.clear();
    g_seatCount = 0;
    HyprlandAPI::removeDispatcher(g_handle, "lupa:stop");
    HyprlandAPI::removeDispatcher(g_handle, "lupa:kill");
    closeFifo();
    g_tickListener.reset();
    g_moveListener.reset();
    g_buttonListener.reset();
    g_axisListener.reset();
    g_keyListener.reset();
    g_focusListener.reset();
    g_closeListener.reset();
    g_destroyListener.reset();
    g_exitListener.reset();
    if (g_grabHook) {
        HyprlandAPI::removeFunctionHook(g_handle, g_grabHook);
        g_grabHook = nullptr;
    }
    if (g_dragHook) {
        HyprlandAPI::removeFunctionHook(g_handle, g_dragHook);
        g_dragHook = nullptr;
    }
    g_injector.reset();
}
