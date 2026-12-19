#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/config/shared/actions/ConfigActions.hpp>
#include <hyprland/src/desktop/state/ViewState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/ipc/s1/S1.hpp>
#include <hyprland/src/keybinds/Resolver.hpp>
#if __has_include(<hyprland/src/seat/SeatManager.hpp>)
#include <hyprland/src/seat/SeatManager.hpp>
#define SEAT Seat::mgr()
#else
#include <hyprland/src/managers/SeatManager.hpp>
#define SEAT g_pSeatManager
#endif
#include <linux/input-event-codes.h>
#include <chrono>
#include <cctype>
#include <sstream>
#include <unordered_map>

namespace CA = Config::Actions;
static HANDLE PHANDLE = nullptr;

static uint32_t now() {
    using namespace std::chrono;
    return duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count();
}

static PHLWINDOW window(const std::string& addr) {
    return Desktop::viewState()->query().selector("address:" + addr).runWindow();
}

static bool aim(PHLWINDOW w, double x, double y) {
    auto surf = w->resource();
    if (!surf) return false;
    const Vector2D local = Vector2D{x, y} - w->getWindowMainSurfaceBox().pos();
    SEAT->setPointerFocus(surf, local);
    SEAT->sendPointerMotion(now(), local);
    return true;
}

static const std::unordered_map<char, std::pair<std::string, bool>> SYMBOLS = {
    {' ', {"space", false}}, {'.', {"period", false}}, {',', {"comma", false}}, {'-', {"minus", false}}, {'/', {"slash", false}},
    {';', {"semicolon", false}}, {'\'', {"apostrophe", false}}, {'=', {"equal", false}}, {'[', {"bracketleft", false}},
    {']', {"bracketright", false}}, {'\\', {"backslash", false}}, {'`', {"grave", false}}, {'!', {"1", true}}, {'@', {"2", true}},
    {'#', {"3", true}}, {'$', {"4", true}}, {'%', {"5", true}}, {'^', {"6", true}}, {'&', {"7", true}}, {'*', {"8", true}},
    {'(', {"9", true}}, {')', {"0", true}}, {'_', {"minus", true}}, {'+', {"equal", true}}, {'?', {"slash", true}},
    {':', {"semicolon", true}}, {'"', {"apostrophe", true}}, {'<', {"comma", true}}, {'>', {"period", true}},
    {'{', {"bracketleft", true}}, {'}', {"bracketright", true}}, {'|', {"backslash", true}}, {'~', {"grave", true}}};

static bool typeChar(PHLWINDOW w, char c) {
    std::string name;
    bool        shift = false;
    if (std::islower(c) || std::isdigit(c)) name = std::string(1, c);
    else if (std::isupper(c)) { name = std::string(1, std::tolower(c)); shift = true; }
    else if (auto it = SYMBOLS.find(c); it != SYMBOLS.end()) { name = it->second.first; shift = it->second.second; }
    else return false;
    const auto key = Keybinds::resolver()->resolveKeycode(name);
    return key && CA::pass(Keybinds::modMaskFromString(shift ? "SHIFT" : ""), *key, w);
}

static std::string run(const std::string& line) {
    std::istringstream in(line);
    std::string dome, verb, addr;
    in >> dome >> verb >> addr;
    if (verb == "ping") return "ok";
    const auto w = window(addr);
    if (!w) return "err: no window " + addr;

    if (verb == "focus") return CA::focus(w) ? "ok" : "err: focus";
    if (verb == "border") {
        std::string color;
        in >> color;
        if (color == "none") {
            w->m_ruleApplicator->activeBorderColor().unset(Desktop::Types::PRIORITY_SET_PROP);
            w->m_ruleApplicator->inactiveBorderColor().unset(Desktop::Types::PRIORITY_SET_PROP);
            return "ok";
        }
        const bool ok = CA::setProp("active_border_color", color, w) && CA::setProp("inactive_border_color", color, w);
        return ok ? "ok" : "err: border";
    }
    if (verb == "type") {
        std::string text;
        std::getline(in, text);
        if (!text.empty() && text[0] == ' ') text.erase(0, 1);
        for (char c : text)
            if (!typeChar(w, c)) return std::string("err: cannot type ") + c;
        return "ok";
    }
    if (verb == "key") {
        std::string combo;
        in >> combo;
        std::string mods;
        const auto plus = combo.rfind('+');
        if (plus != std::string::npos) {
            mods = combo.substr(0, plus);
            for (auto& c : mods) c = c == '+' ? ' ' : std::toupper(c);
            combo = combo.substr(plus + 1);
        }
        const auto key = Keybinds::resolver()->resolveKeycode(combo);
        if (!key) return "err: " + key.error();
        return CA::pass(Keybinds::modMaskFromString(mods), *key, w) ? "ok" : "err: key";
    }
    double x = 0, y = 0;
    in >> x >> y;
    if (!aim(w, x, y)) return "err: no surface";
    if (verb == "click") {
        int b = 0;
        in >> b;
        const uint32_t btn = b == 1 ? BTN_RIGHT : b == 2 ? BTN_MIDDLE : BTN_LEFT;
        SEAT->sendPointerButton(now(), btn, WL_POINTER_BUTTON_STATE_PRESSED);
        SEAT->sendPointerFrame();
        SEAT->sendPointerButton(now(), btn, WL_POINTER_BUTTON_STATE_RELEASED);
        SEAT->sendPointerFrame();
        return "ok";
    }
    if (verb == "scroll") {
        int dy = 0;
        in >> dy;
        SEAT->sendPointerAxis(now(), WL_POINTER_AXIS_VERTICAL_SCROLL, dy * 15.0, dy, dy * 120, WL_POINTER_AXIS_SOURCE_WHEEL,
                                     WL_POINTER_AXIS_RELATIVE_DIRECTION_IDENTICAL);
        SEAT->sendPointerFrame();
        return "ok";
    }
    return "err: unknown " + verb;
}

APICALL EXPORT std::string PLUGIN_API_VERSION() { return HYPRLAND_API_VERSION; }

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    PHANDLE = handle;
    if (std::string(__hyprland_api_get_hash()) != __hyprland_api_get_client_hash())
        throw std::runtime_error("[dome-hypr] built for another Hyprland version; run hyprpm update");
    HyprlandAPI::registerHyprCtlCommand(PHANDLE, IPC::Socket1::SCommand{
        .name = "dome", .match = IPC::Socket1::COMMAND_MATCH_PREFIX,
        .handler = [](const IPC::Socket1::SRequest& r) { return IPC::Socket1::SResponse(run(r.command)); }});
    return {"dome-hypr", "dome's eyes and hands: input to one window and agent borders", "yyyumeniku", "0.1"};
}

APICALL EXPORT void PLUGIN_EXIT() {}
