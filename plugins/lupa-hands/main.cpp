#define WLR_USE_UNSTABLE

#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/devices/IKeyboard.hpp>
#include <hyprland/src/desktop/state/ViewState.hpp>
#include <hyprland/src/desktop/view/Popup.hpp>
#include <hyprland/src/desktop/view/WLSurface.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/ipc/s1/S1.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/protocols/XDGShell.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>
#include <hyprland/src/protocols/core/DataDevice.hpp>
#include <hyprland/src/protocols/core/Seat.hpp>

#include <chrono>
#include <cstring>
#include <map>
#include <set>
#include <sstream>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>

using Surface = SP<CWLSurfaceResource>;

static HANDLE         handle_ = nullptr;
static CFunctionHook* grabHook = nullptr;
static CFunctionHook* dragHook = nullptr;
static CFunctionHook* wakeHook = nullptr;
static bool           dragged  = false;

static SP<IDataDevice> (CWLDataDeviceProtocol::*deviceFor)(wl_client*)                            = nullptr;
static void (CWLDataDeviceProtocol::*sendSelection)(SP<IDataDevice>, SP<IDataSource>) = nullptr;

static struct {
    WP<CWLSurfaceResource> pointer, keyboard;
    Vector2D               origin, at;
    std::set<uint32_t>     buttons, keys;
    xkb_keymap*            keymap = nullptr;
    xkb_state*             state  = nullptr;
} hand;

static uint32_t now() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now().time_since_epoch()).count();
}

static SP<CWLSeatResource> seatOf(const Surface& s) {
    return s ? g_pSeatManager->seatResourceForClient(s->client()) : nullptr;
}

static bool same(const Surface& a, const Surface& b) {
    return a && b && a->client() == b->client();
}

template <typename F>
static bool pointers(const Surface& s, F&& f) {
    bool any = false;
    if (auto seat = seatOf(s))
        for (auto& weak : seat->m_pointers)
            if (auto p = weak.lock(); p && p->good()) {
                f(p);
                any = true;
            }
    return any;
}

template <typename F>
static bool keyboards(const Surface& s, F&& f) {
    bool any = false;
    if (auto seat = seatOf(s))
        for (auto& weak : seat->m_keyboards)
            if (auto k = weak.lock(); k && k->good()) {
                f(k);
                any = true;
            }
    return any;
}

static bool userHolds(const Surface& s) {
    return same(s, g_pSeatManager->m_state.keyboardFocus.lock()) || same(s, g_pSeatManager->m_state.pointerFocus.lock());
}

static void sendMods(const Surface& s) {
    keyboards(s, [&](auto& k) {
        k->sendMods(xkb_state_serialize_mods(hand.state, XKB_STATE_MODS_DEPRESSED), 0, 0, xkb_state_serialize_layout(hand.state, XKB_STATE_LAYOUT_EFFECTIVE));
    });
}

static void leavePointer() {
    const auto old = hand.pointer.lock();
    if (!old)
        return;
    pointers(old, [&](auto& p) {
        for (auto b : hand.buttons)
            p->sendButton(now(), b, WL_POINTER_BUTTON_STATE_RELEASED);
        p->sendLeave();
    });
    if (const auto real = g_pSeatManager->m_state.pointerFocus.lock(); same(old, real))
        if (const auto view = Desktop::View::CWLSurface::fromResource(real))
            if (const auto box = view->getSurfaceBoxGlobal())
                pointers(real, [&](auto& p) { p->sendEnter(real, g_pInputManager->getMouseCoordsInternal() - box->pos()); });
    pointers(old, [](auto& p) { p->sendFrame(); });
    hand.buttons.clear();
    hand.pointer.reset();
}

static void dropKeys() {
    if (hand.state)
        xkb_state_unref(hand.state);
    if (hand.keymap)
        xkb_keymap_unref(hand.keymap);
    hand.state  = nullptr;
    hand.keymap = nullptr;
    hand.keys.clear();
    hand.keyboard.reset();
}

static void leaveKeyboard() {
    const auto old = hand.keyboard.lock();
    if (old)
        keyboards(old, [&](auto& k) {
            for (auto key : hand.keys)
                k->sendKey(now(), key, WL_KEYBOARD_KEY_STATE_RELEASED);
            k->sendMods(0, 0, 0, 0);
            k->sendLeave();
        });
    if (const auto real = g_pSeatManager->m_state.keyboardFocus.lock(); same(old, real)) {
        const auto dev = g_pSeatManager->m_keyboard.lock();
        wl_array   none;
        wl_array_init(&none);
        keyboards(real, [&](auto& k) {
            k->sendEnter(real, &none);
            if (dev)
                k->sendMods(dev->m_modifiersState.depressed, dev->m_modifiersState.latched, dev->m_modifiersState.locked, dev->m_modifiersState.group);
        });
        wl_array_release(&none);
    }
    dropKeys();
}

static void finish() {
    leavePointer();
    leaveKeyboard();
}

static std::string point(const PHLWINDOW& w, const Vector2D& local) {
    const auto main = w->resource();
    if (!main)
        return "no surface";
    const Vector2D base   = w->getWindowMainSurfaceBox().pos();
    const Vector2D global = base + local;
    Surface        target = hand.pointer.lock();
    if (hand.buttons.empty() || !target) {
        Vector2D origin = base;
        target          = main;
        if (const auto head = w->popupHead())
            if (const auto popup = head->at(global, true); popup && popup->resource()) {
                target = popup->resource();
                origin = popup->coordsGlobal();
            }
        if (const auto [sub, inner] = target->at(global - origin, true); sub) {
            origin = global - inner;
            target = sub;
        }
        hand.origin = origin;
    }
    hand.at = global - hand.origin;
    if (hand.pointer.lock() != target) {
        leavePointer();
        const bool shared = same(target, g_pSeatManager->m_state.pointerFocus.lock());
        if (!pointers(target, [&](auto& p) {
                if (shared)
                    p->sendLeave();
                p->sendEnter(target, hand.at);
            }))
            return "no pointer";
        hand.pointer = target;
    }
    pointers(target, [&](auto& p) {
        p->sendMotion(now(), hand.at);
        p->sendFrame();
    });
    return "";
}

static std::string hold(const PHLWINDOW& w) {
    const auto target = w->resource();
    if (!target)
        return "no surface";
    if (hand.keyboard.lock() == target)
        return "";
    leaveKeyboard();
    const auto dev = g_pSeatManager->m_keyboard.lock();
    if (!dev || !dev->m_xkbKeymap)
        return "no keymap";
    const bool shared = same(target, g_pSeatManager->m_state.keyboardFocus.lock());
    wl_array   none;
    wl_array_init(&none);
    const bool any = keyboards(target, [&](auto& k) {
        if (shared)
            k->sendLeave();
        k->sendEnter(target, &none);
        k->sendMods(0, 0, 0, dev->m_modifiersState.group);
    });
    wl_array_release(&none);
    if (!any)
        return "no keyboard";
    hand.keyboard = target;
    hand.keymap   = xkb_keymap_ref(dev->m_xkbKeymap);
    hand.state    = xkb_state_new(hand.keymap);
    xkb_state_update_mask(hand.state, 0, 0, 0, 0, 0, dev->m_modifiersState.group);
    return "";
}

static void offer(const Surface& s) {
    const auto dev = (PROTO::data.get()->*deviceFor)(s->client());
    if (const auto held = g_pSeatManager->m_selection.currentSelection.lock(); dev && held)
        (PROTO::data.get()->*sendSelection)(dev, held);
}

static uint32_t codeFor(const std::string& name) {
    const auto want = xkb_keysym_from_name(name.c_str(), XKB_KEYSYM_NO_FLAGS);
    if (want == XKB_KEY_NoSymbol)
        return 0;
    for (auto code = xkb_keymap_min_keycode(hand.keymap); code <= xkb_keymap_max_keycode(hand.keymap); ++code) {
        const auto        layout = xkb_state_key_get_layout(hand.state, code);
        const xkb_keysym_t* syms = nullptr;
        if (layout != XKB_LAYOUT_INVALID && xkb_keymap_key_get_syms_by_level(hand.keymap, code, layout, 0, &syms) == 1 && syms[0] == want)
            return code;
    }
    return 0;
}

static std::string key(const PHLWINDOW& w, const std::string& name, bool down) {
    if (const auto bad = hold(w); !bad.empty())
        return bad;
    const auto code = codeFor(name);
    if (!code)
        return "unknown key";
    const auto target = hand.keyboard.lock();
    if (down && hand.keys.empty())
        offer(target);
    keyboards(target, [&](auto& k) { k->sendKey(now(), code - 8, down ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED); });
    if (down)
        hand.keys.insert(code - 8);
    else
        hand.keys.erase(code - 8);
    if (xkb_state_update_key(hand.state, code, down ? XKB_KEY_DOWN : XKB_KEY_UP))
        sendMods(target);
    return "";
}

class TextKeyboard : public IKeyboard {
  public:
    TextKeyboard(const std::string& text, int fd) {
        m_xkbKeymapV1String = text;
        m_xkbKeymapV1FD     = Hyprutils::OS::CFileDescriptor(fd);
    }
    uint32_t getCapabilities() override { return HID_INPUT_CAPABILITY_KEYBOARD; }
    bool     isVirtual() const override { return true; }
    SP<Aquamarine::IKeyboard> aq() override { return nullptr; }
};

class OwnPointer : public IPointer {
  public:
    OwnPointer() { m_deviceName = "lupa-hands"; }
    bool                     isVirtual() const override { return true; }
    SP<Aquamarine::IPointer> aq() override { return nullptr; }
};

static SP<IPointer> own;

static SP<TextKeyboard> keymapFor(const std::vector<uint32_t>& chars) {
    std::ostringstream codes, syms;
    for (size_t i = 0; i < chars.size(); ++i) {
        const auto sym = chars[i] == '\n' ? XKB_KEY_Return : chars[i] == '\t' ? XKB_KEY_Tab : xkb_utf32_to_keysym(chars[i]);
        char       name[64];
        if (sym == XKB_KEY_NoSymbol || xkb_keysym_get_name(sym, name, sizeof(name)) <= 0)
            return nullptr;
        codes << "<K" << i << "> = " << i + 9 << ";";
        syms << "key <K" << i << "> { [ " << name << " ] };";
    }
    const std::string text = "xkb_keymap { xkb_keycodes \"lupa\" { minimum = 8; maximum = 255; " + codes.str() +
        " }; xkb_types \"lupa\" { type \"ONE_LEVEL\" { modifiers = none; level_name[Level1] = \"Any\"; }; }; xkb_compatibility \"lupa\" { interpret Any+AnyOf(all) { action = "
        "SetMods(modifiers=modMapMods,clearLocks); }; }; xkb_symbols \"lupa\" { " +
        syms.str() + " }; };";
    const int fd = memfd_create("lupa-keymap", MFD_CLOEXEC);
    if (fd < 0)
        return nullptr;
    if (write(fd, text.c_str(), text.size() + 1) != static_cast<ssize_t>(text.size() + 1)) {
        close(fd);
        return nullptr;
    }
    return makeShared<TextKeyboard>(text, fd);
}

static std::string type(const PHLWINDOW& w, const std::string& hex) {
    std::vector<uint32_t> text;
    if (hex.empty() || hex.size() % 8)
        return "bad text";
    for (size_t i = 0; i < hex.size(); i += 8)
        text.push_back(std::stoul(hex.substr(i, 8), nullptr, 16));
    if (const auto bad = hold(w); !bad.empty())
        return bad;
    const auto            target = hand.keyboard.lock();
    std::vector<uint32_t> chars;
    std::map<uint32_t, uint32_t> code;
    for (auto c : text)
        if (code.emplace(c, chars.size() + 1).second)
            chars.push_back(c);
    if (chars.size() > 200)
        return "too many characters";
    const auto map  = keymapFor(chars);
    const auto real = g_pSeatManager->m_keyboard.lock();
    if (!map || !real)
        return "cannot type that";
    keyboards(target, [&](auto& k) {
        k->sendKeymap(map);
        k->sendMods(0, 0, 0, 0);
        for (auto c : text) {
            k->sendKey(now(), code[c], WL_KEYBOARD_KEY_STATE_PRESSED);
            k->sendKey(now(), code[c], WL_KEYBOARD_KEY_STATE_RELEASED);
        }
        k->sendKeymap(real);
    });
    sendMods(target);
    return "";
}

static std::string run(const std::string& line) {
    std::istringstream in(line);
    std::string        lupa, verb, addr;
    in >> lupa >> verb;
    if (verb == "ping")
        return "ok";
    if (verb == "end") {
        finish();
        return "ok";
    }
    if (verb == "rest") {
        if (userHolds(hand.pointer.lock()) || !hand.buttons.empty())
            leavePointer();
        if (userHolds(hand.keyboard.lock()) || !hand.keys.empty())
            leaveKeyboard();
        return "ok";
    }
    in >> addr;
    const auto w = Desktop::viewState()->query().selector("address:" + addr).runWindow();
    if (!w || !w->mapped())
        return "no window";
    if (w->backend().isX11())
        return "x11";
    std::string bad = "unknown step";
    if (verb == "can") {
        std::string need;
        in >> need;
        bad = need == "pointer" && !pointers(w->resource(), [](auto&) {}) ? "no pointer" : "";
    }
    if (verb == "move") {
        Vector2D at;
        in >> at.x >> at.y;
        bad = point(w, at);
    } else if (verb == "down" || verb == "up") {
        uint32_t button = 0;
        in >> button;
        const auto target = hand.pointer.lock();
        if (!target)
            return "no pointer";
        const bool down = verb == "down";
        pointers(target, [&](auto& p) {
            p->sendButton(now(), button, down ? WL_POINTER_BUTTON_STATE_PRESSED : WL_POINTER_BUTTON_STATE_RELEASED);
            p->sendFrame();
        });
        if (down)
            hand.buttons.insert(button);
        else
            hand.buttons.erase(button);
        bad = !down && dragged ? "drag" : "";
        dragged = false;
    } else if (verb == "scroll") {
        int dx = 0, dy = 0;
        in >> dx >> dy;
        const auto target = hand.pointer.lock();
        if (!target)
            return "no pointer";
        pointers(target, [&](auto& p) {
            p->sendAxisSource(WL_POINTER_AXIS_SOURCE_WHEEL);
            for (const auto& [axis, n] : {std::pair{WL_POINTER_AXIS_HORIZONTAL_SCROLL, dx}, std::pair{WL_POINTER_AXIS_VERTICAL_SCROLL, dy}})
                if (n) {
                    p->sendAxisDiscrete(axis, n);
                    p->sendAxisValue120(axis, n * 120);
                    p->sendAxis(now(), axis, n * 15.0);
                }
            p->sendFrame();
        });
        bad = "";
    } else if (verb == "press" || verb == "release") {
        std::string name;
        in >> name;
        bad = key(w, name, verb == "press");
    } else if (verb == "text") {
        std::string hex;
        in >> hex;
        bad = type(w, hex);
    }
    return bad.empty() ? "ok" : bad;
}

static bool mine(const Surface& s) {
    return s && !same(s, g_pSeatManager->m_state.keyboardFocus.lock()) && (same(s, hand.pointer.lock()) || same(s, hand.keyboard.lock()));
}

static void grab(CXDGShellProtocol* self, SP<CXDGPopupResource> popup) {
    const auto xdg = popup ? popup->m_surface.lock() : nullptr;
    if (xdg && mine(xdg->m_surface.lock()))
        return;
    reinterpret_cast<decltype(&grab)>(grabHook->m_original)(self, popup);
}

static void drag(CWLDataDeviceProtocol* self, WP<CWLDataSourceResource> source, Surface icon, Surface origin) {
    if (!hand.buttons.empty() && same(origin, hand.pointer.lock())) {
        if (const auto live = source.lock())
            live->cancelled();
        dragged = true;
        return;
    }
    reinterpret_cast<decltype(&drag)>(dragHook->m_original)(self, source, icon, origin);
}

static void wake(Desktop::View::CWindow* self, bool force) {
    if (!mine(self->resource()))
        reinterpret_cast<decltype(&wake)>(wakeHook->m_original)(self, force);
}

static void* find(const std::string& name) {
    for (const auto& f : HyprlandAPI::findFunctionsByName(handle_, name.substr(name.rfind(':') + 1)))
        if (f.demangled.starts_with(name + "("))
            return f.address;
    return nullptr;
}

template <typename M>
static bool bind(M& member, const std::string& name) {
    const std::pair<void*, ptrdiff_t> raw{find(name), 0};
    static_assert(sizeof(raw) == sizeof(member));
    std::memcpy(&member, &raw, sizeof(member));
    return raw.first;
}

static CFunctionHook* hook(const std::string& name, void* to) {
    void* at = find(name);
    auto* h  = at ? HyprlandAPI::createFunctionHook(handle_, at, to) : nullptr;
    return h && h->hook() ? h : nullptr;
}

APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    handle_ = handle;
    if (std::string(__hyprland_api_get_hash()) != __hyprland_api_get_client_hash())
        throw std::runtime_error("[lupa-hands] built for another Hyprland");
    grabHook = hook("CXDGShellProtocol::addOrStartGrab", reinterpret_cast<void*>(&grab));
    dragHook = hook("CWLDataDeviceProtocol::initiateDrag", reinterpret_cast<void*>(&drag));
    wakeHook = hook("Desktop::View::CWindow::activate", reinterpret_cast<void*>(&wake));
    if (!grabHook || !dragHook || !wakeHook || !bind(deviceFor, "CWLDataDeviceProtocol::dataDeviceForClient") || !bind(sendSelection, "CWLDataDeviceProtocol::sendSelectionToDevice"))
        throw std::runtime_error("[lupa-hands] this Hyprland is not supported");
    own         = makeShared<OwnPointer>();
    own->m_self = own;
    g_pInputManager->newMouse(own);
    static auto focus = Event::bus()->m_events.input.keyboard.focus.listen([](Surface s) {
        if (same(s, hand.keyboard.lock()))
            dropKeys();
    });
    HyprlandAPI::registerHyprCtlCommand(handle_, IPC::Socket1::SCommand{
        .name = "lupa", .match = IPC::Socket1::COMMAND_MATCH_PREFIX,
        .handler = [](const IPC::Socket1::SRequest& r) { return IPC::Socket1::SResponse(run(r.command)); }});
    return {"lupa-hands", "Pointer and keys for one window, without focus and beside the user's own", "yudae", "1.0.0"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    finish();
    if (own)
        g_pInputManager->destroyPointer(own);
    own.reset();
}
