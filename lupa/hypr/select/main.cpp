#define WLR_USE_UNSTABLE

#include <hyprland/src/Compositor.hpp>
#include <hyprland/src/config/values/types/ColorValue.hpp>
#include <hyprland/src/config/values/types/IntValue.hpp>
#include <hyprland/src/desktop/state/ViewState.hpp>
#include <hyprland/src/desktop/view/window/Window.hpp>
#include <hyprland/src/desktop/view/window/WindowPresentation.hpp>
#include <hyprland/src/event/EventBus.hpp>
#include <hyprland/src/ipc/s1/S1.hpp>
#include <hyprland/src/ipc/s2/S2.hpp>
#include <hyprland/src/output/Monitor.hpp>
#include <hyprland/src/plugins/HookSystem.hpp>
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/plugins/PluginSystem.hpp>
#include <hyprland/src/pointer/PointerManager.hpp>
#include <hyprland/src/render/ElementRenderer.hpp>
#include <hyprland/src/render/OpenGL.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/render/Shader.hpp>
#include <hyprland/src/render/ShaderLoader.hpp>
#include <hyprland/src/render/pass/BorderPassElement.hpp>
#include <hyprland/src/render/pass/SurfacePassElement.hpp>

extern "C" {
#include <lua.h>
#include <lauxlib.h>
}

#include <algorithm>
#include <cctype>
#include <charconv>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <format>
#include <functional>
#include <map>
#include <optional>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>

static HANDLE PHANDLE = nullptr;

struct STarget {
    uintptr_t    address = 0;
    std::string  agent;
    CHyprColor   color;
    PHLWINDOWREF window;
};

struct SLupaShader {
    SP<CShader> shader;
    GLint       color = -1;
    GLint       time  = -1;
    GLint       size  = -1;
    GLint       mode  = -1;
};

struct SRenderState {
    bool                  hasTarget = false;
    bool                  active    = false;
    uintptr_t             address   = 0;
    SP<Render::ITexture>  texture;
    CHyprColor            color;
    Vector2D              size;
    int                   mode = 0;
};

struct SFx {
    CHyprColor color;
    int        mode = 0;
};

static std::vector<STarget>                      g_targets;
static std::vector<CHyprSignalListener>          g_listeners;
static std::vector<CFunctionHook*>               g_hooks;
static std::map<Render::SShaderVariant, SLupaShader> g_shaders;
static std::map<Monitor::CMonitor*, std::chrono::steady_clock::time_point> g_lastTick;
static SP<Config::Values::CColorValue>           g_colHover;
static SP<Config::Values::CIntValue>             g_borderSize;
static SP<Event::CEventBus::CCustomEvent>        g_event;
static std::vector<SP<IPC::Socket1::SCommand>>   g_commands;
static std::vector<std::string>                  g_luaNames;
static SRenderState                              g_render;
static bool                                      g_hoverOn   = false;
static uintptr_t                                 g_hoverAddr = 0;
static bool                                      g_hooksReady = false;
static bool                                      g_initialized = false;
static std::chrono::steady_clock::time_point     g_start;

using FnGetShaderVariant     = WP<CShader> (*)(Render::GL::CHyprOpenGLImpl*, Render::ePreparedFragmentShader, const Render::SShaderVariant&);
using FnRenderTextureInternal = void (*)(Render::GL::CHyprOpenGLImpl*, Render::CRenderContext&, SP<Render::ITexture>, const CBox&,
                                         const Render::GL::CHyprOpenGLImpl::STextureRenderData&);
using FnDrawSurface           = void (*)(Render::IElementRenderer*, Render::CRenderContext&, WP<CSurfacePassElement>, const CRegion&);

static FnGetShaderVariant      g_origGetShaderVariant     = nullptr;
static FnRenderTextureInternal g_origRenderTextureInternal = nullptr;
static FnDrawSurface           g_origDrawSurface          = nullptr;



static std::string trimCopy(std::string_view in) {
    size_t a = 0;
    size_t b = in.size();
    while (a < b && std::isspace(static_cast<unsigned char>(in[a])))
        a++;
    while (b > a && std::isspace(static_cast<unsigned char>(in[b - 1])))
        b--;
    return std::string{in.substr(a, b - a)};
}

static std::optional<uintptr_t> parseAddress(std::string s) {
    s = trimCopy(s);
    if (s.rfind("address:", 0) == 0)
        s = s.substr(8);
    if (s.size() < 3 || s[0] != '0' || (s[1] != 'x' && s[1] != 'X'))
        return std::nullopt;
    s = s.substr(2);
    uintptr_t value = 0;
    auto [ptr, ec] = std::from_chars(s.data(), s.data() + s.size(), value, 16);
    if (ec != std::errc{} || ptr != s.data() + s.size())
        return std::nullopt;
    return value;
}

static std::optional<uint64_t> parseHexValue(std::string_view s) {
    if (s.empty())
        return std::nullopt;
    uint64_t value = 0;
    auto [ptr, ec] = std::from_chars(s.data(), s.data() + s.size(), value, 16);
    if (ec != std::errc{} || ptr != s.data() + s.size())
        return std::nullopt;
    return value;
}

static std::optional<CHyprColor> parseColor(std::string s) {
    s = trimCopy(s);
    if (s.empty())
        return std::nullopt;
    std::string lower = s;
    std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    if (lower.rfind("rgba(", 0) == 0 && lower.back() == ')') {
        s = s.substr(5, s.size() - 6);
        lower = lower.substr(5, lower.size() - 6);
    } else if (lower.rfind("rgb(", 0) == 0 && lower.back() == ')') {
        s = s.substr(4, s.size() - 5);
        lower = lower.substr(4, lower.size() - 5);
    }
    if (!s.empty() && s[0] == '#') {
        s = s.substr(1);
        auto value = parseHexValue(s);
        if (!value)
            return std::nullopt;
        if (s.size() == 6)
            return CHyprColor{static_cast<uint64_t>(0xFF000000ULL | *value)};
        if (s.size() == 8)
            return CHyprColor{static_cast<uint64_t>(((*value & 0xFFULL) << 24) | (*value >> 8))};
        return std::nullopt;
    }
    if (lower.rfind("0x", 0) == 0) {
        s = s.substr(2);
        auto value = parseHexValue(s);
        if (!value)
            return std::nullopt;
        if (s.size() == 6)
            return CHyprColor{static_cast<uint64_t>(0xFF000000ULL | *value)};
        if (s.size() == 8)
            return CHyprColor{*value};
        return std::nullopt;
    }
    auto value = parseHexValue(s);
    if (!value)
        return std::nullopt;
    if (s.size() == 6)
        return CHyprColor{static_cast<uint64_t>(0xFF000000ULL | *value)};
    if (s.size() == 8)
        return CHyprColor{static_cast<uint64_t>(((*value & 0xFFULL) << 24) | (*value >> 8))};
    return std::nullopt;
}

static PHLWINDOW windowByAddress(uintptr_t address) {
    if (!address || !Desktop::viewState())
        return nullptr;
    for (const auto& w : Desktop::viewState()->windows()) {
        if (w && reinterpret_cast<uintptr_t>(w.get()) == address)
            return w;
    }
    return nullptr;
}

static CHyprColor hoverColor() {
    if (g_colHover)
        return CHyprColor{static_cast<uint64_t>(g_colHover->value())};
    return CHyprColor{0xFF7AA2F7ULL};
}

static int borderSize() {
    if (!g_borderSize)
        return 2;
    return static_cast<int>(std::clamp<Config::INTEGER>(g_borderSize->value(), 0, 20));
}

static void pruneTargets() {
    std::erase_if(g_targets, [](const STarget& t) { return t.window.expired(); });
}

static std::optional<SFx> effectiveFx(uintptr_t address) {
    if (!address)
        return std::nullopt;
    for (const auto& t : g_targets) {
        if (t.address == address && !t.window.expired())
            return SFx{t.color, 0};
    }
    if (g_hoverOn && g_hoverAddr == address)
        return SFx{hoverColor(), 1};
    return std::nullopt;
}

static void damageWindowIf(PHLWINDOW w) {
    if (w && g_pHyprRenderer && Desktop::View::validMapped(w))
        g_pHyprRenderer->damageWindow(w);
}

static void emitChosen(uintptr_t address) {
    const std::string text = std::format("0x{:x}", address);
    if (IPC::Socket2::sock())
        IPC::Socket2::sock()->postEvent(IPC::Socket2::SEvent{.event = "lupaselect", .data = text});
    if (g_event) {
        std::vector<Event::CEventBus::CCustomEvent::ValidVariant> args{text};
        (void)g_event->emit(args);
    }
}

static void forgetWindow(uintptr_t address) {
    if (!address)
        return;
    if (g_hoverAddr == address)
        g_hoverAddr = 0;
    std::erase_if(g_targets, [address](const STarget& t) { return t.address == address; });
}

static float lupaSeconds() {
    return std::chrono::duration<float>(std::chrono::steady_clock::now() - g_start).count();
}

static const std::string SHADER_PRELUDE = R"GLSL(
uniform vec4 lupaColor;
uniform float lupaTime;
uniform vec2 lupaSize;
uniform int lupaMode;

void lupaShade(inout vec4 c, vec2 uv) {
    vec2 sz = max(lupaSize, vec2(1.0));
    vec2 p = uv * sz;
    float edge = min(min(p.x, sz.x - p.x), min(p.y, sz.y - p.y));
    float range = clamp(min(sz.x, sz.y) * 0.10, 14.0, 56.0);
    float g = clamp(1.0 - edge / range, 0.0, 1.0);
    g = g * g * (3.0 - 2.0 * g);
    float band = 0.0;
    float lines = 0.0;
    if (lupaMode == 0) {
        float scan = fract(uv.y * 0.9 - lupaTime * 0.12);
        band = smoothstep(0.0, 0.08, scan) * (1.0 - smoothstep(0.08, 0.22, scan));
        lines = 0.5 + 0.5 * sin(p.y * 0.55 - lupaTime * 3.0);
    }
    float a = lupaColor.a * g * (lupaMode == 0 ? (0.18 + 0.42 * band + 0.08 * lines) : 0.26);
    c.rgb = mix(c.rgb, lupaColor.rgb, clamp(a, 0.0, 0.85));
    c.rgb += lupaColor.rgb * (lupaMode == 0 ? g * band * 0.20 * lupaColor.a : 0.0);
    c.a = max(c.a, g * lupaColor.a * (lupaMode == 0 ? 0.35 + 0.25 * band : 0.18));
}
)GLSL";

static SLupaShader* lupaShaderFor(Render::GL::CHyprOpenGLImpl* self, const Render::SShaderVariant& variant) {
    auto existing = g_shaders.find(variant);
    if (existing != g_shaders.end())
        return existing->second.shader ? &existing->second : nullptr;

    SLupaShader entry;
    if (!self || !self->m_shaders || !Render::g_pShaderLoader) {
        g_shaders.emplace(variant, entry);
        return nullptr;
    }

    std::string source = Render::g_pShaderLoader->getVariantSource(Render::SH_FRAG_SURFACE, variant);
    const auto mainPos = source.find("void main(");
    const auto outPos  = source.find("fragColor = pixColor;");
    if (mainPos == std::string::npos || outPos == std::string::npos) {
        g_shaders.emplace(variant, entry);
        return nullptr;
    }
    source.insert(mainPos, SHADER_PRELUDE + "\n");
    const auto callPos = source.find("fragColor = pixColor;");
    source.insert(callPos, "lupaShade(pixColor, v_texcoord);\n    ");

    entry.shader = makeShared<CShader>();
    if (!entry.shader->createProgram(self->m_shaders->TEXVERTSRC, source, true, true)) {
        entry.shader.reset();
        g_shaders.emplace(variant, entry);
        return nullptr;
    }
    entry.color = glGetUniformLocation(entry.shader->program(), "lupaColor");
    entry.time  = glGetUniformLocation(entry.shader->program(), "lupaTime");
    entry.size  = glGetUniformLocation(entry.shader->program(), "lupaSize");
    entry.mode  = glGetUniformLocation(entry.shader->program(), "lupaMode");

    auto [it, inserted] = g_shaders.emplace(variant, std::move(entry));
    return it->second.shader ? &it->second : nullptr;
}

static WP<CShader> hookGetShaderVariant(Render::GL::CHyprOpenGLImpl* self, Render::ePreparedFragmentShader frag, const Render::SShaderVariant& variant) {
    if (!g_origGetShaderVariant)
        return {};
    if (!g_render.active || !g_render.hasTarget || frag != Render::SH_FRAG_SURFACE)
        return g_origGetShaderVariant(self, frag, variant);

    SLupaShader* entry = lupaShaderFor(self, variant);
    if (!entry)
        return g_origGetShaderVariant(self, frag, variant);

    glUseProgram(entry->shader->program());
    if (entry->color >= 0)
        glUniform4f(entry->color, static_cast<float>(g_render.color.r), static_cast<float>(g_render.color.g), static_cast<float>(g_render.color.b),
                    static_cast<float>(g_render.color.a));
    if (entry->time >= 0)
        glUniform1f(entry->time, lupaSeconds());
    if (entry->size >= 0)
        glUniform2f(entry->size, static_cast<float>(g_render.size.x), static_cast<float>(g_render.size.y));
    if (entry->mode >= 0)
        glUniform1i(entry->mode, g_render.mode);
    return entry->shader;
}

static void hookRenderTextureInternal(Render::GL::CHyprOpenGLImpl* self, Render::CRenderContext& ctx, SP<Render::ITexture> tex, const CBox& box,
                                      const Render::GL::CHyprOpenGLImpl::STextureRenderData& data) {
    if (!g_origRenderTextureInternal)
        return;
    const bool previous = g_render.active;
    g_render.active     = g_render.hasTarget && g_render.texture && tex == g_render.texture;
    g_origRenderTextureInternal(self, ctx, tex, box, data);
    g_render.active = previous;
}

static void hookDrawSurface(Render::IElementRenderer* self, Render::CRenderContext& ctx, WP<CSurfacePassElement> element, const CRegion& damage) {
    if (!g_origDrawSurface)
        return;
    const SRenderState previous = g_render;
    g_render.hasTarget          = false;
    g_render.active             = false;
    auto el                     = element.get();
    if (el && el->m_data.pWindow && el->m_data.mainSurface && !el->m_data.popup && el->m_data.texture) {
        const auto address = reinterpret_cast<uintptr_t>(el->m_data.pWindow.get());
        if (auto fx = effectiveFx(address)) {
            g_render.hasTarget = true;
            g_render.address   = address;
            g_render.texture   = el->m_data.texture;
            g_render.color     = fx->color;
            g_render.mode      = fx->mode;
            g_render.size      = el->m_data.pWindow->size(Desktop::View::IGeometric::GEOMETRIC_CURRENT);
        }
    }
    g_origDrawSurface(self, ctx, element, damage);
    g_render = previous;
}

static void updateHover() {
    if (!g_hoverOn || !Pointer::mgr() || !Desktop::viewState())
        return;
    const auto pos  = Pointer::mgr()->position();
    const auto win  = Desktop::viewState()->hitTest().windowAt(
        pos, Desktop::View::ALLOW_FLOATING | Desktop::View::RESERVED_EXTENTS | Desktop::View::INPUT_EXTENTS);
    const auto addr = win ? reinterpret_cast<uintptr_t>(win.get()) : 0;
    if (addr == g_hoverAddr)
        return;
    const auto old = g_hoverAddr;
    const auto oldWindow = windowByAddress(old);
    g_hoverAddr = addr;
    damageWindowIf(oldWindow);
    damageWindowIf(win);
}

static void drawBorders(Event::SRenderStageEvent e) {
    if (e.stage != RENDER_POST_WINDOWS || !e.context || !e.monitor)
        return;
    pruneTargets();
    const int BORDER = borderSize();
    if (BORDER <= 0 || (g_targets.empty() && !(g_hoverOn && g_hoverAddr)))
        return;

    const auto PMONITOR = e.monitor;
    auto&      ctx      = e.context->get();
    for (const auto& w : Desktop::viewState()->windows()) {
        if (!w)
            continue;
        const auto fx = effectiveFx(reinterpret_cast<uintptr_t>(w.get()));
        if (!fx || !Desktop::View::validMapped(w) || !g_pHyprRenderer->shouldRenderWindow(w, PMONITOR))
            continue;

        const auto presentation = w->presentation().renderPresentation();
        CBox       box          = w->getWindowMainSurfaceBox();
        box.translate(presentation.floatingOffset - PMONITOR->m_position + presentation.workspaceOffset);
        box.scale(PMONITOR->m_scale).round();
        if (box.w < 1 || box.h < 1)
            continue;

        const float ALPHA = std::clamp(presentation.alpha * presentation.fadeAlpha * presentation.workspaceAlpha, 0.F, 1.F);
        if (ALPHA <= 0.F)
            continue;
        const double ROUND     = w->presentation().rounding();
        const float  ROUNDPOWR = w->presentation().roundingPower();
        const double CORR      = BORDER * (M_SQRT2 - 1.0) * std::max(2.0 - ROUNDPOWR, 0.0);

        CBorderPassElement::SBorderData data;
        data.box           = box;
        data.grad1         = Config::CGradientValueData(fx->color);
        data.round         = static_cast<int>(std::round(ROUND * PMONITOR->m_scale));
        data.outerRound    = static_cast<int>(std::round(((ROUND + BORDER) - CORR) * PMONITOR->m_scale));
        data.roundingPower = ROUNDPOWR;
        data.borderSize    = BORDER;
        data.a             = ALPHA;
        data.window        = w;
        Render::IHyprRenderer::addPassElement(ctx, makeUnique<CBorderPassElement>(data));
    }
}

static void tickShimmer(PHLMONITOR monitor) {
    if (!monitor || !g_pHyprRenderer)
        return;
    pruneTargets();
    if (g_targets.empty())
        return;

    const auto NOW   = std::chrono::steady_clock::now();
    auto&      last  = g_lastTick[monitor.get()];
    const double MINMS = 900.0 / std::clamp(monitor->m_refreshRate, 1.F, 1000.F);
    if (last.time_since_epoch().count() != 0 && std::chrono::duration<double, std::milli>(NOW - last).count() < MINMS)
        return;

    bool damaged = false;
    for (const auto& t : g_targets) {
        auto w = t.window.lock();
        if (!w || !Desktop::View::validMapped(w))
            continue;
        if (!g_pHyprRenderer->shouldRenderWindow(w, monitor))
            continue;
        g_pHyprRenderer->damageWindow(w);
        damaged = true;
    }
    if (damaged)
        last = NOW;
}

static SDispatchResult dispatchTarget(std::string args) {
    std::istringstream stream(args);
    std::string addressToken, agent, colorToken, extra;
    if (!(stream >> addressToken >> agent >> colorToken) || (stream >> extra))
        return SDispatchResult{.success = false, .error = "usage: lupa-select:target <window-address> <agent> <rgba>"};

    const auto address = parseAddress(addressToken);
    if (!address)
        return SDispatchResult{.success = false, .error = "invalid window address"};
    auto w = windowByAddress(*address);
    if (!w || !Desktop::View::validMapped(w))
        return SDispatchResult{.success = false, .error = "window not found"};
    const auto color = parseColor(colorToken);
    if (!color)
        return SDispatchResult{.success = false, .error = "invalid rgba"};

    for (auto& t : g_targets) {
        if (t.address == *address) {
            t.agent  = agent;
            t.color  = *color;
            t.window = w;
            damageWindowIf(w);
            return SDispatchResult{};
        }
    }
    g_targets.push_back(STarget{.address = *address, .agent = agent, .color = *color, .window = w});
    damageWindowIf(w);
    return SDispatchResult{};
}

static void clearHover(bool emit) {
    const auto old    = g_hoverAddr;
    const auto oldWin = windowByAddress(old);
    if (emit && old && oldWin && Desktop::View::validMapped(oldWin))
        emitChosen(old);
    g_hoverOn   = false;
    g_hoverAddr = 0;
    damageWindowIf(oldWin);
}

static SDispatchResult dispatchClear(std::string args) {
    args = trimCopy(args);
    if (args.empty() || args == "all") {
        std::vector<PHLWINDOW> windows;
        for (const auto& t : g_targets) {
            if (auto w = t.window.lock())
                windows.push_back(w);
        }
        g_targets.clear();
        for (auto& w : windows)
            damageWindowIf(w);
        clearHover(false);
        return SDispatchResult{};
    }
    if (args == "hover") {
        clearHover(false);
        return SDispatchResult{};
    }
    if (const auto address = parseAddress(args)) {
        const auto w = windowByAddress(*address);
        std::erase_if(g_targets, [&](const STarget& t) { return t.address == *address; });
        if (g_hoverAddr == *address)
            g_hoverAddr = 0;
        damageWindowIf(w);
        return SDispatchResult{};
    }
    std::vector<PHLWINDOW> windows;
    for (const auto& t : g_targets) {
        if (t.agent == args) {
            if (auto w = t.window.lock())
                windows.push_back(w);
        }
    }
    std::erase_if(g_targets, [&](const STarget& t) { return t.agent == args; });
    for (auto& w : windows)
        damageWindowIf(w);
    return SDispatchResult{};
}

static SDispatchResult dispatchHover(std::string args) {
    args = trimCopy(args);
    if (args == "on") {
        if (!g_hoverOn) {
            g_hoverOn   = true;
            g_hoverAddr = 0;
            updateHover();
        }
        return SDispatchResult{};
    }
    if (args == "off") {
        if (g_hoverOn)
            clearHover(true);
        return SDispatchResult{};
    }
    return SDispatchResult{.success = false, .error = "usage: lupa-select:hover <on|off>"};
}

static int luaFail(lua_State* L, const std::string& message) {
    lua_pushstring(L, message.c_str());
    return lua_error(L);
}

static int luaTargetRun(lua_State* L) {
    const char* address = lua_tostring(L, lua_upvalueindex(1));
    const char* agent   = lua_tostring(L, lua_upvalueindex(2));
    const char* rgba    = lua_tostring(L, lua_upvalueindex(3));
    const auto  result  = dispatchTarget(std::format("{} {} {}", address ? address : "", agent ? agent : "", rgba ? rgba : ""));
    if (!result.success)
        return luaFail(L, "lupa-select:target: " + result.error);
    return 0;
}

static int luaTarget(lua_State* L) {
    if (lua_gettop(L) != 3 || !lua_isstring(L, 1) || !lua_isstring(L, 2) || !lua_isstring(L, 3))
        return luaFail(L, "lupa_select.target: expected (window-address, agent, rgba)");
    lua_pushvalue(L, 1);
    lua_pushvalue(L, 2);
    lua_pushvalue(L, 3);
    lua_pushcclosure(L, luaTargetRun, 3);
    return 1;
}

static int luaClearRun(lua_State* L) {
    const char* spec   = lua_tostring(L, lua_upvalueindex(1));
    const auto  result = dispatchClear(spec ? spec : "");
    if (!result.success)
        return luaFail(L, "lupa-select:clear: " + result.error);
    return 0;
}

static int luaClear(lua_State* L) {
    if (lua_gettop(L) > 1 || (lua_gettop(L) == 1 && !lua_isstring(L, 1)))
        return luaFail(L, "lupa_select.clear: expected optional (window|agent)");
    if (lua_gettop(L) == 1)
        lua_pushvalue(L, 1);
    else
        lua_pushstring(L, "all");
    lua_pushcclosure(L, luaClearRun, 1);
    return 1;
}

static int luaHoverRun(lua_State* L) {
    const char* state  = lua_tostring(L, lua_upvalueindex(1));
    const auto  result = dispatchHover(state ? state : "");
    if (!result.success)
        return luaFail(L, "lupa-select:hover: " + result.error);
    return 0;
}

static int luaHover(lua_State* L) {
    if (lua_gettop(L) != 1 || !lua_isstring(L, 1))
        return luaFail(L, "lupa_select.hover: expected (on|off)");
    lua_pushvalue(L, 1);
    lua_pushcclosure(L, luaHoverRun, 1);
    return 1;
}

static int luaRunRun(lua_State* L) {
    const char* spec = lua_tostring(L, lua_upvalueindex(1));
    std::istringstream stream(spec ? spec : "");
    std::string command;
    if (!(stream >> command))
        return luaFail(L, "lupa_select.run: empty command");
    std::string rest;
    std::getline(stream, rest);
    rest = trimCopy(rest);
    SDispatchResult result;
    if (command == "lupa-select:target")
        result = dispatchTarget(rest);
    else if (command == "lupa-select:clear")
        result = dispatchClear(rest);
    else if (command == "lupa-select:hover")
        result = dispatchHover(rest);
    else
        return luaFail(L, "lupa_select.run: unknown command " + command);
    if (!result.success)
        return luaFail(L, command + ": " + result.error);
    return 0;
}

static int luaRun(lua_State* L) {
    if (lua_gettop(L) != 1 || !lua_isstring(L, 1))
        return luaFail(L, "lupa_select.run: expected a command string");
    lua_pushvalue(L, 1);
    lua_pushcclosure(L, luaRunRun, 1);
    return 1;
}

static bool registerLua(HANDLE handle, const char* name, PLUGIN_LUA_FN fn) {
    if (!HyprlandAPI::addLuaFunction(handle, "lupa_select", name, fn))
        return false;
    g_luaNames.push_back(name);
    return true;
}

static void registerCtl(HANDLE handle, const std::string& name, std::function<SDispatchResult(std::string)> fn) {
    IPC::Socket1::SCommand command;
    command.name    = name;
    command.match   = IPC::Socket1::COMMAND_MATCH_PREFIX;
    command.handler = [name, fn = std::move(fn)](const IPC::Socket1::SRequest& request) -> IPC::Socket1::SResponse {
        std::string args = request.command;
        if (args.rfind(name, 0) == 0)
            args = args.substr(name.size());
        const auto result = fn(trimCopy(args));
        if (!result.success)
            return IPC::Socket1::SResponse{"error: " + result.error};
        return IPC::Socket1::SResponse{"ok"};
    };
    if (auto registered = HyprlandAPI::registerHyprCtlCommand(handle, std::move(command)))
        g_commands.push_back(registered);
}

static CFunctionHook* installHook(HANDLE handle, const char* name, const char* filter, void* destination, void** trampoline,
                                  std::vector<CFunctionHook*>& hooks) {
    const auto matches = HyprlandAPI::findFunctionsByName(handle, name);
    for (const auto& match : matches) {
        if (filter && match.signature.find(filter) == std::string::npos)
            continue;
        auto* hook = HyprlandAPI::createFunctionHook(handle, match.address, destination);
        if (!hook)
            continue;
        if (!hook->hook()) {
            HyprlandAPI::removeFunctionHook(handle, hook);
            continue;
        }
        *trampoline = hook->m_original;
        hooks.push_back(hook);
        return hook;
    }
    return nullptr;
}

static void removeHooks(HANDLE handle) {
    for (auto* hook : g_hooks)
        HyprlandAPI::removeFunctionHook(handle, hook);
    g_hooks.clear();
    g_origGetShaderVariant      = nullptr;
    g_origRenderTextureInternal = nullptr;
    g_origDrawSurface           = nullptr;
    g_hooksReady                = false;
}

APICALL EXPORT std::string PLUGIN_API_VERSION() {
    return HYPRLAND_API_VERSION;
}

APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    PHANDLE = handle;

    if (g_initialized)
        return {"lupa-select", "Window targeting highlight and agent glow", "yudae", "0.1.0"};

    if (g_pPluginSystem) {
        for (const auto* PLUGIN : g_pPluginSystem->getAllPlugins()) {
            if (PLUGIN && PLUGIN->m_name == "lupa-select" && PLUGIN->m_handle != handle)
                return {"lupa-select", "Window targeting highlight and agent glow", "yudae", "0.1.0"};
        }
    }

    if (std::string{__hyprland_api_get_hash()} != std::string{__hyprland_api_get_client_hash()}) {
        HyprlandAPI::addNotification(PHANDLE, "[lupa-select] Version mismatch: rebuild against the running Hyprland", CHyprColor{1.0, 0.2, 0.2, 1.0}, 5000);
        throw std::runtime_error("[lupa-select] Version mismatch");
    }

    g_start = std::chrono::steady_clock::now();

    g_colHover = makeShared<Config::Values::CColorValue>("plugin:lupa-select:col.hover", "Window targeting hover accent color", 0xFF7AA2F7);
    g_borderSize =
        makeShared<Config::Values::CIntValue>("plugin:lupa-select:border_size", "Window highlight border width in logical px", 2,
                                              Config::Values::SIntValueOptions{.min = 0, .max = 20});
    HyprlandAPI::addConfigValueV2(PHANDLE, g_colHover);
    HyprlandAPI::addConfigValueV2(PHANDLE, g_borderSize);
    HyprlandAPI::reloadConfig();

    HyprlandAPI::addDispatcherV2(PHANDLE, "lupa-select:target", dispatchTarget);
    HyprlandAPI::addDispatcherV2(PHANDLE, "lupa-select:clear", dispatchClear);
    HyprlandAPI::addDispatcherV2(PHANDLE, "lupa-select:hover", dispatchHover);
    registerCtl(PHANDLE, "lupa-select:target", dispatchTarget);
    registerCtl(PHANDLE, "lupa-select:clear", dispatchClear);
    registerCtl(PHANDLE, "lupa-select:hover", dispatchHover);
    registerLua(PHANDLE, "target", luaTarget);
    registerLua(PHANDLE, "clear", luaClear);
    registerLua(PHANDLE, "hover", luaHover);
    registerLua(PHANDLE, "run", luaRun);

    if (!Render::GL::g_pHyprOpenGL) {
        HyprlandAPI::addNotification(PHANDLE, "[lupa-select] OpenGL backend unavailable, borders only", CHyprColor{1.0, 0.6, 0.2, 1.0}, 4000);
    } else {
        if (!Render::GL::g_pHyprOpenGL->m_shadersInitialized)
            Render::GL::g_pHyprOpenGL->initShaders();
        const bool okSurface = installHook(PHANDLE, "drawSurface", nullptr, reinterpret_cast<void*>(&hookDrawSurface),
                                           reinterpret_cast<void**>(&g_origDrawSurface), g_hooks) != nullptr;
        const bool okTexture = okSurface && installHook(PHANDLE, "renderTextureInternal", nullptr, reinterpret_cast<void*>(&hookRenderTextureInternal),
                                                        reinterpret_cast<void**>(&g_origRenderTextureInternal), g_hooks) != nullptr;
        const bool okShader  = okTexture && installHook(PHANDLE, "getShaderVariant", "SShaderVariant", reinterpret_cast<void*>(&hookGetShaderVariant),
                                                        reinterpret_cast<void**>(&g_origGetShaderVariant), g_hooks) != nullptr;
        if (okSurface && okTexture && okShader) {
            g_hooksReady = true;
        } else {
            removeHooks(PHANDLE);
            HyprlandAPI::addNotification(PHANDLE, "[lupa-select] Window shader hooks unavailable (another plugin may own them), borders only",
                                         CHyprColor{1.0, 0.6, 0.2, 1.0}, 5000);
        }
    }

    g_event = makeShared<Event::CEventBus::CCustomEvent>("lupaselect", std::vector<Event::CEventBus::CCustomEvent::eType>{Event::CEventBus::CCustomEvent::TYPE_STRING});
    HyprlandAPI::addEvent(PHANDLE, g_event);

    g_listeners.emplace_back(Event::bus()->m_events.render.stage.listen([](Event::SRenderStageEvent e) { drawBorders(e); }));
    g_listeners.emplace_back(Event::bus()->m_events.render.preChecks.listen([](PHLMONITOR monitor) { tickShimmer(monitor); }));
    g_listeners.emplace_back(Event::bus()->m_events.input.mouse.move.listen([] { updateHover(); }));
    g_listeners.emplace_back(Event::bus()->m_events.window.close.listen([](PHLWINDOW w) {
        if (w)
            forgetWindow(reinterpret_cast<uintptr_t>(w.get()));
    }));
    g_listeners.emplace_back(Event::bus()->m_events.window.kill.listen([](PHLWINDOW w) {
        if (w)
            forgetWindow(reinterpret_cast<uintptr_t>(w.get()));
    }));

    g_initialized = true;
    return {"lupa-select", "Window targeting highlight and agent glow", "yudae", "0.1.0"};
}

APICALL EXPORT void PLUGIN_EXIT() {
    std::vector<PHLWINDOW> windows;
    for (const auto& t : g_targets) {
        if (auto w = t.window.lock())
            windows.push_back(w);
    }
    if (auto w = windowByAddress(g_hoverAddr))
        windows.push_back(w);
    for (auto& w : windows)
        damageWindowIf(w);

    g_listeners.clear();
    removeHooks(PHANDLE);
    for (const auto& name : g_luaNames)
        HyprlandAPI::removeLuaFunction(PHANDLE, "lupa_select", name);
    g_luaNames.clear();
    g_commands.clear();
    if (g_event) {
        HyprlandAPI::removeEvent(PHANDLE, "lupaselect");
        g_event.reset();
    }
    g_targets.clear();
    g_shaders.clear();
    g_lastTick.clear();
    g_hoverOn    = false;
    g_hoverAddr  = 0;
    g_render     = {};
    g_initialized = false;
}
