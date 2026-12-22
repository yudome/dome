#define WLR_USE_UNSTABLE

#include <any>
#include <chrono>
#include <cstring>
#include <functional>
#include <map>
#include <set>
#include <sstream>
#include <sys/mman.h>
#include <unistd.h>
#include <xkbcommon/xkbcommon.h>

#define private public
#include <hyprland/src/xwayland/XWayland.hpp>
#include <hyprland/src/protocols/core/DataDevice.hpp>
#include <hyprland/src/protocols/core/Seat.hpp>
#undef private
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/Compositor.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/devices/IKeyboard.hpp>
#include <hyprland/src/desktop/state/ViewState.hpp>
#include <hyprland/src/desktop/view/Popup.hpp>
#include <hyprland/src/desktop/view/WLSurface.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/ipc/s1/S1.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <hyprland/src/managers/input/InputManager.hpp>
#include <hyprland/src/managers/XWaylandManager.hpp>
#include <hyprland/src/protocols/XDGShell.hpp>
#include <hyprland/src/state/MonitorState.hpp>
#include <hyprland/src/protocols/core/Compositor.hpp>

using Surface = SP<CWLSurfaceResource>;

static HANDLE         handle_ = nullptr;
static CFunctionHook* grabHook = nullptr;
static CFunctionHook* dragHook = nullptr;
static CFunctionHook* wakeHook = nullptr;
static CFunctionHook* aimHook  = nullptr;
static CFunctionHook* keysHook = nullptr;

static SP<IDataDevice> (CWLDataDeviceProtocol::*deviceFor)(wl_client*)                            = nullptr;
static void (CWLDataDeviceProtocol::*sendSelection)(SP<IDataDevice>, SP<IDataSource>) = nullptr;

static struct {
    WP<CWLSurfaceResource> pointer, keyboard;
    Vector2D               origin, at;
    std::set<uint32_t>     buttons, keys;
    xkb_keymap*            keymap = nullptr;
    xkb_state*             state  = nullptr;
    bool                   xTaken = false;
    bool                   mapped = false;
    WP<CWLSurfaceResource> parked;
    double                 scale  = 1;
} hand;

static struct {
    WP<CWLDataSourceResource> source;
    WP<IDataDevice>           device;
    WP<CWLSurfaceResource>    surface;
} carry;

static WP<CWLDataSourceResource> given;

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
    return same(s, g_pSeatManager->m_state.keyboardFocus.lock()) || same(s, g_pSeatManager->m_state.pointerFocus.lock()) || same(s, hand.parked.lock());
}

static void sendMods(const Surface& s) {
    keyboards(s, [&](auto& k) {
        k->sendMods(xkb_state_serialize_mods(hand.state, XKB_STATE_MODS_DEPRESSED), 0, 0, xkb_state_serialize_layout(hand.state, XKB_STATE_LAYOUT_EFFECTIVE));
    });
}

static SP<CXWaylandSurface> xOf(const Surface& s) {
    return s && g_pXWayland && g_pXWayland->m_wm ? g_pXWayland->m_wm->windowForWayland(s) : nullptr;
}

static void settleX() {
    const auto conn = g_pXWayland->m_wm->getConnection();
    free(xcb_get_input_focus_reply(conn, xcb_get_input_focus(conn), nullptr));
}

static std::vector<SP<CXWaylandSurface>> xPopups(const SP<CXWaylandSurface>& of) {
    std::vector<SP<CXWaylandSurface>> out;
    for (const auto& s : g_pXWayland->m_wm->m_surfaces)
        if (s != of && s->m_overrideRedirect && s->m_mapped && s->m_pid == of->m_pid && s->m_surface)
            out.push_back(s);
    return out;
}

static void raiseX(const Surface& surface) {
    const auto x = xOf(surface);
    if (!x)
        return;
    if (!x->m_overrideRedirect)
        x->restackToTop();
    for (const auto& s : xPopups(x))
        s->restackToTop();
    settleX();
}

static void unpark() {
    const auto real = hand.parked.lock();
    hand.parked.reset();
    if (!real || g_pSeatManager->m_state.pointerFocus)
        return;
    const auto view = Desktop::View::CWLSurface::fromResource(real);
    const auto box  = view ? view->getSurfaceBoxGlobal() : std::nullopt;
    if (!box)
        return;
    const auto w     = Desktop::View::CWindow::fromView(view->view());
    const auto scale = w ? w->backend().surfaceScale() : 1.0;
    raiseX(real);
    g_pSeatManager->setPointerFocus(real, (g_pInputManager->getMouseCoordsInternal() - box->pos()) * scale);
    g_pSeatManager->sendPointerFrame();
}

static void letGo() {
    if (const auto device = carry.device.lock())
        device->sendLeave();
    if (const auto source = carry.source.lock())
        source->cancelled();
    carry = {};
    unpark();
}

static void carryTo(const Surface& target, const Vector2D& at) {
    auto& data = PROTO::data;
    if (carry.surface.lock() != target) {
        if (const auto device = carry.device.lock())
            device->sendLeave();
        for (const auto& o : data->m_offers)
            if (o->m_source == carry.source)
                o->m_dead = true;
        carry.surface     = target;
        const auto device = data->dataDeviceForClient(target->client());
        carry.device      = device;
        if (!device)
            return;
        SP<IDataOffer> offer;
        if (const auto wl = device->getWayland()) {
            const auto made = data->m_offers.emplace_back(
                makeShared<CWLDataOfferResource>(makeShared<CWlDataOffer>(wl->m_resource->client(), wl->m_resource->version(), 0), carry.source.lock()));
            if (!made->good()) {
                data->m_offers.pop_back();
                carry.device.reset();
                return;
            }
            made->m_self = made;
            offer        = made;
        } else if (g_pXWayland && g_pXWayland->m_wm)
            offer = g_pXWayland->m_wm->createX11DataOffer(target, carry.source.lock());
        if (!offer)
            return;
        device->sendDataOffer(offer);
        if (const auto wl = offer->getWayland())
            wl->sendData();
        device->sendEnter(wl_display_next_serial(g_pCompositor->m_wlDisplay), target, at, offer);
    }
    if (const auto device = carry.device.lock())
        device->sendMotion(now(), at);
}

static void drop() {
    auto&      data   = PROTO::data;
    const auto device = carry.device.lock();
    if (!device || data->dndActive()) {
        letGo();
        return;
    }
    data->m_dnd.currentSource = carry.source;
    data->m_dnd.focusedDevice = carry.device;
    carry                     = {};
    if (!data->wasDragSuccessful()) {
        data->abortDrag();
        return;
    }
    const bool x11 = !!device->getX11();
    device->sendDrop();
    device->sendLeave();
    data->cleanupDndState(x11, x11, x11);
    unpark();
}

static void leavePointer() {
    const auto old = hand.pointer.lock();
    if (!old)
        return;
    pointers(old, [&](auto& p) {
        for (auto b : hand.buttons)
            p->sendButton(now(), b, WL_POINTER_BUTTON_STATE_RELEASED);
        p->sendLeave();
        p->sendFrame();
    });
    hand.buttons.clear();
    hand.pointer.reset();
    unpark();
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

static void focusX(const SP<CXWaylandSurface>& to) {
    auto& wm = g_pXWayland->m_wm;
    wm->activateSurface(to, !!to);
    settleX();
}

static void unmap() {
    const auto real = g_pSeatManager->m_keyboard.lock();
    if (hand.mapped && real)
        keyboards(hand.keyboard.lock(), [&](auto& k) { k->sendKeymap(real); });
    hand.mapped = false;
}

static void leaveKeyboard() {
    const auto old = hand.keyboard.lock();
    unmap();
    if (old)
        keyboards(old, [&](auto& k) {
            for (auto key : hand.keys)
                k->sendKey(now(), key, WL_KEYBOARD_KEY_STATE_RELEASED);
            k->sendMods(0, 0, 0, 0);
            k->sendLeave();
        });
    if (hand.xTaken && g_pXWayland && g_pXWayland->m_wm)
        focusX(xOf(g_pSeatManager->m_state.keyboardFocus.lock()));
    hand.xTaken = false;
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
    if (carry.source)
        letGo();
    leavePointer();
    leaveKeyboard();
}

static std::string point(const PHLWINDOW& w, const Vector2D& local) {
    const auto main = w->resource();
    if (!main)
        return "no surface";
    const Vector2D base   = w->getWindowMainSurfaceBox().pos();
    const Vector2D global = base + local;
    if (w->backend().isX11() && std::ranges::none_of(State::monitorState()->monitors(), [&](const auto& m) { return m->logicalBox().containsPoint(global); }))
        return "off screen";
    Surface        target = hand.pointer.lock();
    if (hand.buttons.empty() || !target || carry.source) {
        Vector2D origin = base;
        target          = main;
        if (const auto head = w->popupHead())
            if (const auto popup = head->at(global, true); popup && popup->resource()) {
                target = popup->resource();
                origin = popup->coordsGlobal();
            }
        if (const auto x = xOf(main))
            for (const auto& s : xPopups(x)) {
                const auto box = CBox{g_pXWaylandManager->xwaylandToWaylandCoords(s->m_geometry.pos()), s->m_geometry.size() / w->backend().surfaceScale()};
                if (box.containsPoint(global)) {
                    target = s->m_surface.lock();
                    origin = box.pos();
                }
            }
        if (const auto [sub, inner] = target->at(global - origin, true); sub) {
            origin = global - inner;
            target = sub;
        }
        hand.origin = origin;
    }
    hand.at    = global - hand.origin;
    if (carry.source) {
        carryTo(target, hand.at);
        return "";
    }
    hand.scale = w->backend().surfaceScale();
    if (hand.pointer.lock() != target) {
        leavePointer();
        raiseX(target);
        if (const auto real = g_pSeatManager->m_state.pointerFocus.lock(); same(target, real)) {
            g_pSeatManager->setPointerFocus(nullptr, {});
            hand.parked = real;
        }
        if (!pointers(target, [&](auto& p) { p->sendEnter(target, hand.at * hand.scale); }))
            return "no pointer";
        hand.pointer = target;
    }
    pointers(target, [&](auto& p) {
        p->sendMotion(now(), hand.at * hand.scale);
        p->sendFrame();
    });
    return "";
}

static std::string hold(const PHLWINDOW& w) {
    const auto target = w->resource();
    if (!target)
        return "no surface";
    unmap();
    if (hand.keyboard.lock() == target) {
        if (const auto x = xOf(target); x && g_pXWayland->m_wm->m_focusedSurface != x)
            focusX(x);
        return "";
    }
    leaveKeyboard();
    const auto dev = g_pSeatManager->m_keyboard.lock();
    if (!dev || !dev->m_xkbKeymap)
        return "no keymap";
    if (w->backend().isX11() && g_pXWayland && g_pXWayland->m_wm) {
        hand.xTaken = true;
        focusX(xOf(target));
    }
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

static xkb_keysym_t symFor(uint32_t c) {
    return c == '\n' ? XKB_KEY_Return : c == '\t' ? XKB_KEY_Tab : xkb_utf32_to_keysym(c);
}

static SP<TextKeyboard> keymapFor(const std::map<uint32_t, uint32_t>& chars) {
    std::ostringstream codes, syms;
    for (const auto& [c, code] : chars) {
        const auto sym = symFor(c);
        char       name[64];
        if (sym == XKB_KEY_NoSymbol || xkb_keysym_get_name(sym, name, sizeof(name)) <= 0)
            return nullptr;
        codes << "<K" << code << "> = " << code + 8 << ";";
        syms << "key <K" << code << "> { [ " << name << " ] };";
    }
    const std::string text = "xkb_keymap { xkb_keycodes \"lupa\" { minimum = 8; maximum = 255; <LFSH> = 50; " + codes.str() +
        R"( indicator 1 = "Caps Lock"; };
xkb_types "lupa" {
    virtual_modifiers NumLock;
    type "ONE_LEVEL" { modifiers = none; level_name[Level1] = "Any"; };
    type "TWO_LEVEL" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Shift"; };
    type "ALPHABETIC" { modifiers = Shift+Lock; map[Shift] = Level2; map[Lock] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Caps"; };
    type "KEYPAD" { modifiers = Shift+NumLock; map[Shift] = Level2; map[NumLock] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Number"; };
};
xkb_compatibility "lupa" {
    virtual_modifiers NumLock;
    interpret Any+AnyOf(all) { action = SetMods(modifiers=modMapMods,clearLocks); };
    indicator "Caps Lock" { whichModState = locked; modifiers = Lock; };
};
xkb_symbols "lupa" { key <LFSH> { [ Shift_L ] }; modifier_map Shift { <LFSH> }; )" + syms.str() + " }; };";
    const int fd = memfd_create("lupa-keymap", MFD_CLOEXEC);
    if (fd < 0)
        return nullptr;
    if (write(fd, text.c_str(), text.size() + 1) != static_cast<ssize_t>(text.size() + 1)) {
        close(fd);
        return nullptr;
    }
    return makeShared<TextKeyboard>(text, fd);
}

static bool typeKeys(const Surface& target, const std::vector<uint32_t>& text) {
    std::vector<std::pair<uint32_t, bool>> plan;
    const auto                             shift = codeFor("Shift_L");
    for (auto c : text) {
        const auto want = symFor(c);
        bool       got  = false;
        for (auto code = xkb_keymap_min_keycode(hand.keymap); code <= xkb_keymap_max_keycode(hand.keymap) && !got; ++code)
            for (xkb_level_index_t level = 0; level < 2 && !got; ++level) {
                const auto          layout = xkb_state_key_get_layout(hand.state, code);
                const xkb_keysym_t* syms   = nullptr;
                if (layout != XKB_LAYOUT_INVALID && xkb_keymap_key_get_syms_by_level(hand.keymap, code, layout, level, &syms) == 1 && syms[0] == want) {
                    plan.emplace_back(code, level == 1);
                    got = true;
                }
            }
        if (!got || !shift)
            return false;
    }
    const auto press = [&](uint32_t code, bool down) {
        keyboards(target, [&](auto& k) { k->sendKey(now(), code - 8, down ? WL_KEYBOARD_KEY_STATE_PRESSED : WL_KEYBOARD_KEY_STATE_RELEASED); });
        if (xkb_state_update_key(hand.state, code, down ? XKB_KEY_DOWN : XKB_KEY_UP))
            sendMods(target);
    };
    for (const auto& [code, shifted] : plan) {
        if (shifted)
            press(shift, true);
        press(code, true);
        press(code, false);
        if (shifted)
            press(shift, false);
    }
    return true;
}

static std::string type(const PHLWINDOW& w, const std::string& hex) {
    std::vector<uint32_t> text;
    if (hex.empty() || hex.size() % 8)
        return "bad text";
    for (size_t i = 0; i < hex.size(); i += 8)
        text.push_back(std::stoul(hex.substr(i, 8), nullptr, 16));
    if (const auto bad = hold(w); !bad.empty())
        return bad;
    const auto target = hand.keyboard.lock();
    if (typeKeys(target, text))
        return "";
    std::vector<uint32_t> free;
    for (const auto& [from, to] : {std::pair{2, 13}, {16, 27}, {30, 41}, {43, 53}})
        for (int code = from; code <= to; ++code)
            free.push_back(code);
    const auto real = g_pSeatManager->m_keyboard.lock();
    if (!real)
        return "no keymap";
    std::map<uint32_t, uint32_t> code;
    size_t                       used = 0;
    for (auto c : text)
        if (!code.contains(c)) {
            if (c != '\n' && c != '\t' && used == free.size())
                return "too many characters";
            code[c] = c == '\n' ? 28 : c == '\t' ? 15 : free[used++];
        }
    const auto map = keymapFor(code);
    if (!map)
        return "cannot type that";
    keyboards(target, [&](auto& k) {
        k->sendKeymap(map);
        k->sendMods(0, 0, 0, 0);
        for (auto c : text) {
            k->sendKey(now(), code[c], WL_KEYBOARD_KEY_STATE_PRESSED);
            k->sendKey(now(), code[c], WL_KEYBOARD_KEY_STATE_RELEASED);
        }
    });
    hand.mapped = true;
    if (w->backend().isX11())
        return "slow";
    unmap();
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
        if (userHolds(hand.keyboard.lock()) || !hand.keys.empty() || hand.xTaken)
            leaveKeyboard();
        return "ok";
    }
    in >> addr;
    const auto w = Desktop::viewState()->query().selector("address:" + addr).runWindow();
    if (!w || !w->mapped())
        return "no window";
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
        if (carry.source) {
            if (verb == "up")
                drop();
            return "ok";
        }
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
        bad = "";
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
    return s && !same(s, g_pSeatManager->m_state.keyboardFocus.lock()) && (same(s, hand.pointer.lock()) || same(s, hand.keyboard.lock()) || same(s, carry.surface.lock()));
}

static void grab(CXDGShellProtocol* self, SP<CXDGPopupResource> popup) {
    const auto xdg = popup ? popup->m_surface.lock() : nullptr;
    if (xdg && mine(xdg->m_surface.lock()))
        return;
    reinterpret_cast<decltype(&grab)>(grabHook->m_original)(self, popup);
}

static void drag(CWLDataDeviceProtocol* self, WP<CWLDataSourceResource> source, Surface icon, Surface origin) {
    if (!hand.buttons.empty() && same(origin, hand.pointer.lock())) {
        const auto live = source.lock();
        if (live && self->dndActive())
            live->cancelled();
        else if (live) {
            const auto from = hand.pointer.lock();
            const auto at   = hand.at;
            live->markUsed();
            live->m_used = true;
            carry.source = source;
            given        = source;
            self->m_dnd.currentSource = source;
            pointers(from, [](auto& p) {
                p->sendLeave();
                p->sendFrame();
            });
            self->m_dnd.currentSource.reset();
            hand.buttons.clear();
            hand.pointer.reset();
            carryTo(from, at);
        }
        return;
    }
    reinterpret_cast<decltype(&drag)>(dragHook->m_original)(self, source, icon, origin);
}

static void wake(Desktop::View::CWindow* self, bool force) {
    if (!mine(self->resource()))
        reinterpret_cast<decltype(&wake)>(wakeHook->m_original)(self, force);
}

template <typename F>
static void shield(auto&& each, const Surface& busy, F&& change) {
    std::vector<std::function<void()>> back;
    each(busy, [&](auto& r) {
        back.emplace_back([r, on = r->m_currentSurface] { r->m_currentSurface = on; });
        r->m_currentSurface.reset();
    });
    change();
    for (const auto& f : back)
        f();
}

static void aim(CSeatManager* self, Surface surface, const Vector2D& local) {
    const auto real = [&](const Surface& to) {
        std::vector<SP<CWLDataOfferResource>> open;
        const auto                            source = given.lock();
        for (const auto& o : PROTO::data->m_offers)
            if (source && o->m_source.lock() == source && !o->m_dead)
                open.push_back(o);
        auto&      current = PROTO::data->m_dnd.currentSource;
        const bool hers    = source && current.lock() == source;
        if (hers)
            current.reset();
        reinterpret_cast<decltype(&aim)>(aimHook->m_original)(self, to, local);
        if (hers)
            current = given;
        for (const auto& o : open)
            o->m_dead = false;
    };
    const auto busy = hand.pointer.lock();
    if (!busy)
        return real(surface);
    const bool both = same(surface, busy);
    hand.parked.reset();
    if (both)
        hand.parked = surface;
    shield([](auto&&... a) { pointers(a...); }, busy, [&] { real(both ? nullptr : surface); });
}

static void aimKeys(CSeatManager* self, Surface surface) {
    const auto real = [&] { reinterpret_cast<decltype(&aimKeys)>(keysHook->m_original)(self, surface); };
    const auto busy = hand.keyboard.lock();
    if (!busy || same(surface, busy))
        return real();
    shield([](auto&&... a) { keyboards(a...); }, busy, real);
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
    aimHook  = hook("CSeatManager::setPointerFocus", reinterpret_cast<void*>(&aim));
    keysHook = hook("CSeatManager::setKeyboardFocus", reinterpret_cast<void*>(&aimKeys));
    if (!grabHook || !dragHook || !wakeHook || !aimHook || !keysHook || !bind(deviceFor, "CWLDataDeviceProtocol::dataDeviceForClient") || !bind(sendSelection, "CWLDataDeviceProtocol::sendSelectionToDevice"))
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
