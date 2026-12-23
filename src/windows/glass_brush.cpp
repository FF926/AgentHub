// A desktop brush is clipped in the compositor, before it reaches the screen.
// Never extend a system backdrop over the rectangular bounds of this window.
#define NOMINMAX
#include <windows.h>
#include <unknwn.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.System.h>
#include <winrt/Windows.UI.Composition.h>
#include <winrt/Windows.UI.Composition.Desktop.h>
#include <windows.ui.composition.interop.h>
#include <DispatcherQueue.h>

#pragma comment(lib, "windowsapp.lib")
#pragma comment(lib, "CoreMessaging.lib")

namespace {
namespace composition = winrt::Windows::UI::Composition;
namespace system_api = winrt::Windows::System;
using winrt::Windows::Foundation::Numerics::float2;

struct Glass {
    system_api::DispatcherQueueController queue{nullptr};
    composition::Compositor compositor{nullptr};
    composition::Desktop::DesktopWindowTarget target{nullptr};
    composition::SpriteVisual sprite{nullptr};

    explicit Glass(HWND hwnd) {
        if (!system_api::DispatcherQueue::GetForCurrentThread()) {
            DispatcherQueueOptions options{sizeof(DispatcherQueueOptions), DQTYPE_THREAD_CURRENT, DQTAT_COM_NONE};
            winrt::check_hresult(CreateDispatcherQueueController(options,
                reinterpret_cast<ABI::Windows::System::IDispatcherQueueController**>(winrt::put_abi(queue))));
        }
        compositor = composition::Compositor();
        namespace desktop = ABI::Windows::UI::Composition::Desktop;
        auto interop = compositor.as<desktop::ICompositorDesktopInterop>();
        winrt::check_hresult(interop->CreateDesktopWindowTarget(hwnd, false,
            reinterpret_cast<desktop::IDesktopWindowTarget**>(winrt::put_abi(target))));
        sprite = compositor.CreateSpriteVisual();
        // The visual has zero size until its first clip has been installed.
        sprite.Brush(compositor.CreateHostBackdropBrush());
        target.Root(sprite);
    }
};
}

extern "C" void* agenthub_glass_create(HWND hwnd) noexcept {
    try { return new Glass(hwnd); }
    catch (...) { return nullptr; }
}

extern "C" bool agenthub_glass_clip(void* handle, int width, int height,
                                   int radius, bool notch) noexcept {
    if (!handle || width < 1 || height < 1) return false;
    try {
        auto& glass = *static_cast<Glass*>(handle);
        const float w = static_cast<float>(width), h = static_cast<float>(height);
        const float r = static_cast<float>(radius);
        const float2 bottom{r, r};
        const float2 top = notch ? float2{0.f, 0.f} : bottom;
        // Keep the brush inside the opaque part of the native region. The
        // translucent antialias samples are drawn only by the HUD fringe.
        const float inset = (w > 4 && h > 4) ? 1.f : 0.f;
        auto clip = glass.compositor.CreateRectangleClip(
            inset, inset, w - inset, h - inset, top, top, bottom, bottom);
        glass.sprite.Clip(clip);
        glass.sprite.Size(float2{w, h});
        return true;
    } catch (...) { return false; }
}

extern "C" void agenthub_glass_destroy(void* handle) noexcept {
    delete static_cast<Glass*>(handle);
}
