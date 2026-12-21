//! Pingfeng 覆盖层:全屏置顶、点击穿透的不透明窗口。
//! 说明:HWND 交换链只支持不透明模式(DXGI_ALPHA_MODE_IGNORE),逐像素透明必须走
//! DirectComposition 或 UpdateLayeredWindow。这里改为"自己算好整屏合成结果再整屏显示",
//! 不依赖窗口透明,行为稳定。
//! SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) 让桌面复制抓不到本窗口,避免回授。
//! 若该调用失败（最低支持系统 Windows 10 2004），主循环禁止抓屏，回退半透明黑层调暗。
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use windows::core::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Overlay {
    pub hwnd: HWND,
    pub swap: IDXGISwapChain1,
    /// ResizeBuffers 前必须释放本地引用，重建成功后重新 GetBuffer 填充
    pub back: Option<ID3D11Texture2D>,
    pub black: ID3D11Texture2D,
    pub w: u32,
    pub h: u32,
    /// 层级变化事件钩子；安装失败时为 None，运行期退化为纯备用定时器
    pub zorder_hook: Option<HWINEVENTHOOK>,
    /// SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) 是否成功；失败时主循环禁止抓屏，回退半透明黑层调暗
    pub wda_ok: bool,
}

const WDA_EXCLUDEFROMCAPTURE: u32 = 0x00000011;
/// 窗口过程里收到 WM_HOTKEY 时记录热键编号,主循环读取后清零
static PENDING_HOTKEY: AtomicI32 = AtomicI32::new(0);
/// 窗口过程收到 WM_DISPLAYCHANGE / WM_DEVICECHANGE 时置位，主循环读取后清零
static DISPLAY_CHANGED: AtomicBool = AtomicBool::new(false);
/// 最近一次 EVENT_OBJECT_REORDER 的毫秒时间戳，回调只写这个原子量
static LAST_REORDER_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 层级变化事件回调：只记录时间戳，不调用任何 Win32 API，避免重入。
/// WINEVENT_OUTOFCONTEXT 表示回调由安装线程的消息队列派发，
/// 主循环的 Overlay::pump() 每帧泵消息，因此回调和主循环在同一线程执行。
extern "system" fn reorder_callback(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _idobject: i32,
    _idchild: i32,
    _idthread: u32,
    _dwmtime: u32,
) {
    LAST_REORDER_MS.store(now_ms(), Ordering::SeqCst);
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY => {
                PENDING_HOTKEY.store(wp.0 as i32, Ordering::SeqCst);
                LRESULT(0)
            }
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_DISPLAYCHANGE | WM_DEVICECHANGE => {
                DISPLAY_CHANGED.store(true, Ordering::SeqCst);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// 创建 w×h 的 BGRA 纯黑纹理，供 present_black 与覆盖层 resize 复用。
fn create_black_texture(device: &ID3D11Device, w: u32, h: u32) -> Result<ID3D11Texture2D> {
    unsafe {
        let zeros = vec![0u8; (w * h * 4) as usize];
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: zeros.as_ptr() as *const _,
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        let mut black: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: 0,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            },
            Some(&init),
            Some(&mut black),
        )?;
        black.ok_or_else(|| Error::from(HRESULT(0x80004005u32 as i32)))
    }
}

impl Overlay {
    pub fn new(
        device: &ID3D11Device,
        factory: &IDXGIFactory2,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        title: PCWSTR,
    ) -> Result<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let cls_name = w!("PingfengOverlayClass");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: WNDCLASS_STYLES(0),
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: cls_name,
                ..Default::default()
            };
            RegisterClassExW(&wc);

            // 分层窗口 + 常驻 alpha 255:这样窗口对鼠标完全透明,点击和滚轮直接落到下面的程序。
            // 必须显式调用 SetLayeredWindowAttributes 设成常量 alpha,否则逐像素 alpha 会把画面合成掉。
            let style = WS_POPUP;
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex,
                cls_name,
                title,
                style,
                x,
                y,
                w as i32,
                h as i32,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;

            // 让桌面复制抓不到本窗口,避免"抓到自己显示的画面"形成回授
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            let wda_ok = match SetWindowDisplayAffinity(hwnd, WINDOW_DISPLAY_AFFINITY(WDA_EXCLUDEFROMCAPTURE)) {
                Ok(()) => true,
                Err(e) => {
                    crate::logln!("[overlay] 警告：SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) 失败: {e:?}；禁止抓屏并回退半透明黑层调暗（最低支持系统 Windows 10 2004）");
                    false
                }
            };
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: BOOL(0),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };
            let swap = factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None)?;
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;

            // 纯黑纹理：只调暗模式作为半透明黑层内容，不抓屏也就没有回授。
            let black = create_black_texture(device, w, h)?;
            // 监听全局顶层窗口层级变化。WINEVENT_OUTOFCONTEXT 让回调由本线程消息队列派发，
            // WINEVENT_SKIPOWNPROCESS 跳过本进程自己重申置顶产生的事件，避免自激循环。
            let zorder_hook = SetWinEventHook(
                EVENT_OBJECT_REORDER,
                EVENT_OBJECT_REORDER,
                None,
                Some(reorder_callback),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            let zorder_hook = if zorder_hook.is_invalid() { None } else { Some(zorder_hook) };

            Ok(Self { hwnd, swap, back: Some(back), black, w, h, zorder_hook, wda_ok })
        }
    }

    /// 取出并清零窗口过程置位的显示器/设备变化标志
    pub fn take_display_changed() -> bool {
        DISPLAY_CHANGED.swap(false, Ordering::SeqCst)
    }

    /// 在原 HWND 上按新主屏位置与尺寸重建交换链后备缓冲与纯黑纹理，不重建窗口。
    /// 调用前主循环应先 context.Flush()，减少上下文持有旧后备缓冲引用的机会。
    pub fn resize(&mut self, device: &ID3D11Device, x: i32, y: i32, w: u32, h: u32) -> Result<()> {
        unsafe {
            let black = create_black_texture(device, w, h)?;
            self.back = None;
            match self.swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)) {
                Ok(()) => {
                    let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
                    self.back = Some(back);
                    self.black = black;
                    self.w = w;
                    self.h = h;
                }
                Err(e) => {
                    // 尽量取回旧后备缓冲引用，保留旧尺寸状态
                    if let Ok(old_back) = self.swap.GetBuffer(0) {
                        self.back = Some(old_back);
                    }
                    crate::logln!("[overlay] ResizeBuffers({w}x{h}) 失败: {e:?}");
                    return Err(e);
                }
            }
            SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w as i32, h as i32, SWP_NOACTIVATE)?;
            crate::logln!("[overlay] 重建覆盖层: ({x},{y}) {w}x{h}");
            Ok(())
        }
    }

    /// 重申置顶：只改 z-order，不改位置、尺寸，也不抢键盘焦点。
    pub fn reassert_topmost(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
    }

    /// 读出最近一次层级变化事件的毫秒时间戳；返回 0 表示尚未收到事件。
    pub fn last_reorder_ms() -> u64 {
        LAST_REORDER_MS.load(Ordering::SeqCst)
    }

    /// 卸载层级变化事件钩子。重复调用安全。
    pub fn uninstall_zorder_hook(&mut self) {
        if let Some(hook) = self.zorder_hook.take() {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }

    /// 供启动与热重载日志读取当前毫秒时间。
    pub fn now_ms() -> u64 {
        now_ms()
    }

    /// 把计算结果拷到后备缓冲并呈现。后备缓冲为空（重建失败后）时返回错误。
    pub unsafe fn present(&self, ctx: &ID3D11DeviceContext, out: &ID3D11Texture2D) -> Result<()> {
        let back = self.back.as_ref().ok_or_else(|| {
            crate::logln!("[overlay] 后备缓冲为空，无法呈现");
            Error::from(HRESULT(0x80004005u32 as i32))
        })?;
        ctx.CopyResource(back, out);
        let hr = self.swap.Present(0, DXGI_PRESENT(0));
        if hr.is_err() {
            crate::logln!("Present 失败: 0x{:#x}", hr.0 as u32);
        }
        Ok(())
    }

    /// 只调暗模式：呈现纯黑帧，配合 set_alpha 形成半透明黑层。
    pub unsafe fn present_black(&self, ctx: &ID3D11DeviceContext) {
        let Some(back) = self.back.as_ref() else {
            crate::logln!("[overlay] 后备缓冲为空，跳过纯黑帧呈现");
            return;
        };
        ctx.CopyResource(back, &self.black);
        let hr = self.swap.Present(0, DXGI_PRESENT(0));
        if hr.is_err() {
            crate::logln!("Present 失败: 0x{:#x}", hr.0 as u32);
        }
    }

    /// 设置窗口整体透明度：0 全透明，255 不透明。只调暗模式用。
    pub fn set_alpha(&self, alpha: u8) {
        unsafe {
            let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }

    pub fn set_enabled(&self, on: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    /// 取出并清零窗口过程记录的热键编号
    pub fn take_hotkey() -> i32 {
        PENDING_HOTKEY.swap(0, Ordering::SeqCst)
    }

    pub fn pump() -> bool {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }

    /// 注册全局热键:id 由调用方定义,vk 是虚拟键码
    pub fn register_hotkey(hwnd: HWND, id: i32, vk: u32) -> Result<()> {
        unsafe {
            RegisterHotKey(Some(hwnd), id, MOD_CONTROL | MOD_ALT, vk)?;
            Ok(())
        }
    }

    pub fn unregister_hotkey(hwnd: HWND, id: i32) {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), id);
        }
    }
}