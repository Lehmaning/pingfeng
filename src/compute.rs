//! Pingfeng GPU 计算：通用着色器运行器。
//! 引擎按配置指定的名字加载一个当前着色器，每帧固定执行
//! 上传纹理复制 -> 绑定着色器与 cbuffer/UAV -> Dispatch -> 输出 out_tex。
//! `protect` 模式保留高斯模糊作为固定前置步骤；亮度系数 alpha 由主循环逐帧传入，
//! 由着色器自身决定如何使用。着色器加载失败时回退直通，不阻塞启动。
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// 保护着色器 cbuffer 的 feature flags 位（沿用 protect.hlsl 的既有布局）。
pub const FX_BLUR: u32 = 1;
pub const FX_CHECKERBOARD: u32 = 2;
pub const FX_PIXEL: u32 = 4;

const BLUR_SRC: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/blur.hlsl"));
/// dim.hlsl 是开源资产，内嵌进可执行文件，永远走运行时编译。
/// 这样既满足 D3 的"不依赖磁盘 protect.hlsl"，也避免过期的 dim.dxbc 被加载。
const DIM_SRC: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/dim.hlsl"));

/// 每帧传给着色器的通用参数。alpha 由主循环按渐变状态逐帧覆盖；
/// flags 由 from_config 按配置开关置位，protect 着色器据此选择棋盘格/网点分支；
/// from_config 只建立初值，其余字段来自对应配置段。
pub struct ShaderParams {
    pub alpha: f32,
    pub flags: u32,
    pub sigma: f32,
    pub grid: u32,
    pub pix_size: u32,
    pub gamma: f32,
}

impl ShaderParams {
    pub fn from_config(cfg: &crate::config::AppConfig) -> Self {
        let mut flags = 0u32;
        if cfg.blur.enabled { flags |= FX_BLUR; }
        if cfg.checkerboard.enabled { flags |= FX_CHECKERBOARD; }
        if cfg.pixel.enabled { flags |= FX_PIXEL; }
        Self {
            alpha: 1.0,
            flags,
            sigma: cfg.blur.sigma,
            grid: cfg.checkerboard.grid.max(1),
            pix_size: cfg.pixel.size.max(1),
            gamma: 0.0,
        }
    }
}

fn io_err_to_hresult(e: &std::io::Error) -> Error {
    crate::logln!("[io] {e:?}");
    Error::from_hresult(HRESULT(0x80004005u32 as i32))
}

/// 着色器名归一化：合法值只有 "dim" 与 "protect"，未知值回退 "dim"。
fn normalize_shader_name(name: &str) -> String {
    match name {
        "dim" | "protect" => name.to_string(),
        other => {
            crate::logln!("[protector] 未知着色器名 {other}，回退 dim");
            "dim".to_string()
        }
    }
}

pub struct Protector {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub w: u32,
    pub h: u32,
    /// 当前着色器名（归一化后的 dim/protect）。
    shader_name: String,
    /// 当前计算着色器；None 表示加载失败，走直通。
    shader_cs: Option<ID3D11ComputeShader>,
    /// protect 模式的固定前置模糊着色器。
    blur_cs: ID3D11ComputeShader,
    /// 当前着色器 cbuffer（32 字节，覆盖 dim 与 protect 两种布局）。
    shader_cb: ID3D11Buffer,
    blur_cb: ID3D11Buffer,
    pub src_tex: ID3D11Texture2D,
    pub upload_tex: ID3D11Texture2D,
    pub tmp_tex: ID3D11Texture2D,
    pub targ_tex: ID3D11Texture2D,
    pub out_tex: ID3D11Texture2D,
    src_srv: ID3D11ShaderResourceView,
    tmp_srv: ID3D11ShaderResourceView,
    targ_srv: ID3D11ShaderResourceView,
    out_uav: ID3D11UnorderedAccessView,
}

fn tex_desc(w: u32, h: u32, bind: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

/// 与屏风尺寸绑定的五张纹理及其资源视图，重建时整体替换。
struct Targets {
    src_tex: ID3D11Texture2D,
    upload_tex: ID3D11Texture2D,
    tmp_tex: ID3D11Texture2D,
    targ_tex: ID3D11Texture2D,
    out_tex: ID3D11Texture2D,
    src_srv: ID3D11ShaderResourceView,
    tmp_srv: ID3D11ShaderResourceView,
    targ_srv: ID3D11ShaderResourceView,
    out_uav: ID3D11UnorderedAccessView,
}

impl Targets {
    fn new(device: &ID3D11Device, w: u32, h: u32) -> Result<Self> {
        unsafe {
            let mk = |bind: u32| -> Result<ID3D11Texture2D> {
                let mut t: Option<ID3D11Texture2D> = None;
                device.CreateTexture2D(&tex_desc(w, h, bind), None, Some(&mut t))?;
                Ok(t.unwrap())
            };
            let src_tex = mk(D3D11_BIND_SHADER_RESOURCE.0 as u32)?;
            let upload_tex = mk(0)?;
            let uav_bind = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32;
            let tmp_tex = mk(uav_bind)?;
            let targ_tex = mk(uav_bind)?;
            let out_tex = mk(uav_bind)?;

            let srv_of = |t: &ID3D11Texture2D| -> Result<ID3D11ShaderResourceView> {
                let mut v: Option<ID3D11ShaderResourceView> = None;
                device.CreateShaderResourceView(t, None, Some(&mut v))?;
                Ok(v.unwrap())
            };
            let src_srv = srv_of(&src_tex)?;
            let tmp_srv = srv_of(&tmp_tex)?;
            let targ_srv = srv_of(&targ_tex)?;
            let mut out_uav: Option<ID3D11UnorderedAccessView> = None;
            device.CreateUnorderedAccessView(&out_tex, None, Some(&mut out_uav))?;

            Ok(Self {
                src_tex,
                upload_tex,
                tmp_tex,
                targ_tex,
                out_tex,
                src_srv,
                tmp_srv,
                targ_srv,
                out_uav: out_uav.unwrap(),
            })
        }
    }
}

impl Protector {
    pub fn new(device: ID3D11Device, context: ID3D11DeviceContext, w: u32, h: u32, shader_name: &str, path: Option<&str>) -> Result<Self> {
        unsafe {
            crate::logln!("[protector] 建纹理 {w}x{h}");
            let targets = Targets::new(&device, w, h)?;

            // 模糊是 protect 的固定前置，源码内嵌，总是可用。
            let blur_cs = load_shader(&device, "blur", BLUR_SRC)?;

            let normalized = normalize_shader_name(shader_name);
            let shader_cs = load_named_shader(&device, &normalized, path.map(|p| std::path::Path::new(p)));
            if shader_cs.is_none() {
                crate::logln!("[protector] 警告：着色器 {normalized} 不可用，回退直通");
            } else {
                crate::logln!("[protector] 当前着色器就绪：{normalized}");
            }

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: 32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut blur_cb: Option<ID3D11Buffer> = None;
            let mut shader_cb: Option<ID3D11Buffer> = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut blur_cb))?;
            device.CreateBuffer(&cb_desc, None, Some(&mut shader_cb))?;

            Ok(Self {
                device,
                context,
                w,
                h,
                shader_name: normalized,
                shader_cs,
                blur_cs,
                blur_cb: blur_cb.unwrap(),
                shader_cb: shader_cb.unwrap(),
                src_tex: targets.src_tex,
                upload_tex: targets.upload_tex,
                tmp_tex: targets.tmp_tex,
                targ_tex: targets.targ_tex,
                out_tex: targets.out_tex,
                src_srv: targets.src_srv,
                tmp_srv: targets.tmp_srv,
                targ_srv: targets.targ_srv,
                out_uav: targets.out_uav,
            })
        }
    }

    /// 按新的主屏尺寸重建纹理与视图；着色器与 cbuffer 与尺寸无关，不重载。
    /// 同尺寸直接返回成功，重复调用不会重复分配。
    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if w == self.w && h == self.h {
            return Ok(());
        }
        unsafe { self.context.Flush() };
        let targets = Targets::new(&self.device, w, h)?;
        self.w = w;
        self.h = h;
        self.src_tex = targets.src_tex;
        self.upload_tex = targets.upload_tex;
        self.tmp_tex = targets.tmp_tex;
        self.targ_tex = targets.targ_tex;
        self.out_tex = targets.out_tex;
        self.src_srv = targets.src_srv;
        self.tmp_srv = targets.tmp_srv;
        self.targ_srv = targets.targ_srv;
        self.out_uav = targets.out_uav;
        crate::logln!("[protector] 重建纹理 {w}x{h}");
        Ok(())
    }

    /// 热重载着色器：按新名字与可选路径加载。失败时记录警告、置为直通并返回 Err。
    pub fn reload_shader(&mut self, shader_name: &str, path: Option<&str>) -> Result<()> {
        let normalized = normalize_shader_name(shader_name);
        self.shader_cs = load_named_shader(&self.device, &normalized, path.map(|p| std::path::Path::new(p)));
        self.shader_name = normalized;
        if self.shader_cs.is_some() {
            crate::logln!("[protector] 已切换到着色器：{}", self.shader_name);
            Ok(())
        } else {
            crate::logln!("[protector] 警告：加载着色器 {} 失败，保持直通", self.shader_name);
            Err(Error::from_hresult(HRESULT(0x80004005u32 as i32)))
        }
    }

    /// 当前是否处于直通状态（着色器加载失败，输出为抓屏原图）。
    pub fn is_passthrough(&self) -> bool {
        self.shader_cs.is_none()
    }

    /// 主循环据此决定是否抓屏与调度：直通时无需抓屏；
    /// dim 且亮度已达 1.0 时也没有必要。
    pub fn needs_capture(&self, alpha: f32) -> bool {
        !self.is_passthrough() && !(self.current_shader_name() == "dim" && alpha >= 1.0)
    }

    /// 实际加载成功的着色器名；直通时返回请求（归一化后）的名字。
    pub fn current_shader_name(&self) -> &str {
        &self.shader_name
    }

    /// 高斯模糊 src_tex -> targ_tex：横向到 tmp，纵向到 targ。
    unsafe fn blur(&self, sigma: f32) -> Result<()> {
        let radius = (sigma * 3.0).ceil().max(1.0) as u32;
        let ctx = &self.context;
        let _ = ctx.CSSetShader(Some(&self.blur_cs), None);
        let no_srv: [Option<ID3D11ShaderResourceView>; 4] = [None, None, None, None];

        // 横趟：src -> tmp。先清掉可能残留的 UAV/SRV 绑定，D3D11 不允许同一资源同时绑 SRV 和 UAV。
        let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&no_srv));
        ctx.CSSetShaderResources(0, Some(&[Some(self.src_srv.clone()), None, None, None]));
        self.update_blur_cb(radius, 1, sigma)?;
        ctx.CSSetConstantBuffers(0, Some(&[Some(self.blur_cb.clone())]));
        let mut uav: Option<ID3D11UnorderedAccessView> = None;
        self.device.CreateUnorderedAccessView(&self.tmp_tex, None, Some(&mut uav))?;
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav as *const _), None);
        ctx.Dispatch(self.w.div_ceil(8), self.h.div_ceil(8), 1);

        // 纵趟：tmp -> targ。解绑 tmp 的 UAV，再把它绑成 SRV。
        let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&no_srv));
        self.update_blur_cb(radius, 0, sigma)?;
        let mut uav2: Option<ID3D11UnorderedAccessView> = None;
        self.device.CreateUnorderedAccessView(&self.targ_tex, None, Some(&mut uav2))?;
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav2 as *const _), None);
        ctx.CSSetShaderResources(0, Some(&[Some(self.tmp_srv.clone()), None, None, None]));
        ctx.Dispatch(self.w.div_ceil(8), self.h.div_ceil(8), 1);

        // 跑完解绑，避免下一趟绑定冲突。
        let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&no_srv));
        Ok(())
    }

    unsafe fn update_blur_cb(&self, radius: u32, horizontal: u32, sigma: f32) -> Result<()> {
        let ctx = &self.context;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&self.blur_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let words = mapped.pData as *mut u32;
        *words.add(0) = self.w;
        *words.add(1) = self.h;
        *words.add(2) = radius;
        *words.add(3) = horizontal;
        let floats = mapped.pData as *mut f32;
        *floats.add(4) = sigma;
        let _ = ctx.Unmap(&self.blur_cb, 0);
        Ok(())
    }

    /// dim 布局：g_width / g_height / g_alpha / g_pad 四个 float（16 字节，缓冲区为 32 字节）。
    unsafe fn write_dim_cb(&self, p: &ShaderParams) -> Result<()> {
        let ctx = &self.context;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&self.shader_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let floats = mapped.pData as *mut f32;
        *floats.add(0) = self.w as f32;
        *floats.add(1) = self.h as f32;
        *floats.add(2) = p.alpha;
        *floats.add(3) = 0.0;
        let _ = ctx.Unmap(&self.shader_cb, 0);
        Ok(())
    }

    /// protect 布局：width / height / flags / grid / pixsize / alpha / gamma / pad。
    /// flags 原样来自 ShaderParams（配置开关置位）；alpha 原样传入，
    /// 亮度缩放由 protect.hlsl 内部的 g_alpha 完成。
    unsafe fn write_protect_cb(&self, p: &ShaderParams) -> Result<()> {
        let ctx = &self.context;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&self.shader_cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
        let words = mapped.pData as *mut u32;
        *words.add(0) = self.w;
        *words.add(1) = self.h;
        *words.add(2) = p.flags;
        *words.add(3) = p.grid.max(1);
        *words.add(4) = p.pix_size.max(1);
        let floats = mapped.pData as *mut f32;
        *floats.add(5) = p.alpha;
        *floats.add(6) = p.gamma;
        *floats.add(7) = 0.0;
        let _ = ctx.Unmap(&self.shader_cb, 0);
        Ok(())
    }

    /// 单输入调度：src_srv -> out_uav（dim 模式）。
    unsafe fn dispatch_src(&self, cs: &ID3D11ComputeShader) -> Result<()> {
        let ctx = &self.context;
        let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
        let no_srv: [Option<ID3D11ShaderResourceView>; 4] = [None, None, None, None];
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        let _ = ctx.CSSetShader(Some(cs), None);
        ctx.CSSetShaderResources(0, Some(&[Some(self.src_srv.clone()), None, None, None]));
        ctx.CSSetConstantBuffers(0, Some(&[Some(self.shader_cb.clone())]));
        let out_uav_opt: Option<ID3D11UnorderedAccessView> = Some(self.out_uav.clone());
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(&out_uav_opt as *const _), None);
        ctx.Dispatch(self.w.div_ceil(8), self.h.div_ceil(8), 1);
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&no_srv));
        Ok(())
    }

    /// 双输入调度：src_srv + targ_srv -> out_uav（protect 模式）。
    unsafe fn dispatch_src_targ(&self, cs: &ID3D11ComputeShader) -> Result<()> {
        let ctx = &self.context;
        let null_uav: [Option<ID3D11UnorderedAccessView>; 1] = [None];
        let no_srv: [Option<ID3D11ShaderResourceView>; 4] = [None, None, None, None];
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        let _ = ctx.CSSetShader(Some(cs), None);
        ctx.CSSetShaderResources(0, Some(&[Some(self.src_srv.clone()), Some(self.targ_srv.clone()), None, None]));
        ctx.CSSetConstantBuffers(0, Some(&[Some(self.shader_cb.clone())]));
        let out_uav_opt: Option<ID3D11UnorderedAccessView> = Some(self.out_uav.clone());
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(&out_uav_opt as *const _), None);
        ctx.Dispatch(self.w.div_ceil(8), self.h.div_ceil(8), 1);
        let _ = ctx.CSSetUnorderedAccessViews(0, 1, Some(null_uav.as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&no_srv));
        Ok(())
    }

    /// 每帧入口：upload_tex 已是当前画面。复制输入 -> 跑当前着色器 -> 写 out_tex。
    /// 着色器加载失败时 shader_cs 为 None，此处直通复制原图。
    pub unsafe fn run(&self, p: &ShaderParams) -> Result<()> {
        self.context.CopyResource(&self.src_tex, &self.upload_tex);

        let cs = match &self.shader_cs {
            Some(cs) => cs,
            None => {
                self.context.CopyResource(&self.out_tex, &self.src_tex);
                return Ok(());
            }
        };

        if self.shader_name == "protect" {
            // protect 固定前置：模糊 sigma 由配置控制，结果写入 targ_tex。
            self.blur(p.sigma)?;
            self.write_protect_cb(p)?;
            self.dispatch_src_targ(cs)?;
        } else {
            // dim：宽、高、alpha、pad 写入 cbuffer，直接 src_tex -> out_tex。
            self.write_dim_cb(p)?;
            self.dispatch_src(cs)?;
        }
        Ok(())
    }
}

/// 预编译目录：优先取 exe 旁边（分发现场），否则取构建期源码目录。
fn shader_dir() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let p = parent.join("shaders").join("precompiled");
            if p.exists() {
                return p;
            }
        }
    }
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/precompiled"))
}

/// 源码目录：优先取 exe 旁边，否则取构建期源码目录。
fn shader_source_dir() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let p = parent.join("shaders");
            if p.exists() {
                return p;
            }
        }
    }
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders"))
}

/// 按名字加载着色器。path 为 Some(p) 时只在 p 下找 <name>.dxbc / <name>.hlsl；
/// None 时走默认查找：exe 旁 shaders/precompiled/<name>.dxbc 优先，
/// 否则编译源码目录下的 <name>.hlsl。dim 且未提供路径时永远编译内嵌源码，
/// 避免磁盘上过期 dim.dxbc 覆盖源码编译。都找不到时返回 None（回退直通）。
fn load_named_shader(device: &ID3D11Device, name: &str, path: Option<&std::path::Path>) -> Option<ID3D11ComputeShader> {
    if name == "dim" && path.is_none() {
        return match compile_cs(device, DIM_SRC) {
            Ok(cs) => {
                crate::logln!("[protector] 运行时编译 dim.hlsl 成功（内嵌源码）");
                Some(cs)
            }
            Err(e) => {
                crate::logln!("[protector] 警告：编译 dim.hlsl 失败：{e:?}，回退直通");
                None
            }
        };
    }
    let (dxbc_path, src_path) = match path {
        Some(p) => (p.join(format!("{name}.dxbc")), p.join(format!("{name}.hlsl"))),
        None => (
            shader_dir().join(format!("{name}.dxbc")),
            shader_source_dir().join(format!("{name}.hlsl")),
        ),
    };
    if dxbc_path.exists() {
        match std::fs::read(&dxbc_path) {
            Ok(bytes) => unsafe {
                let mut cs: Option<ID3D11ComputeShader> = None;
                match device.CreateComputeShader(&bytes, None, Some(&mut cs)) {
                    Ok(_) => {
                        crate::logln!("[protector] 加载预编译 {}（{} 字节）", dxbc_path.display(), bytes.len());
                        return cs;
                    }
                    Err(e) => {
                        crate::logln!("[protector] 警告：加载 {} 失败：{e:?}，尝试源码", dxbc_path.display());
                    }
                }
            },
            Err(e) => {
                crate::logln!("[protector] 警告：读取 {} 失败：{e}，尝试源码", dxbc_path.display());
            }
        }
    }
    if src_path.exists() {
        match std::fs::read_to_string(&src_path) {
            Ok(src) => match compile_cs(device, &src) {
                Ok(cs) => {
                    crate::logln!("[protector] 运行时编译 {} 成功", src_path.display());
                    return Some(cs);
                }
                Err(e) => {
                    crate::logln!("[protector] 警告：编译 {} 失败：{e:?}，回退直通", src_path.display());
                }
            },
            Err(e) => {
                crate::logln!("[protector] 警告：读取 {} 失败：{e}，回退直通", src_path.display());
            }
        }
    }
    crate::logln!("[protector] 警告：未找到 {} 或 {}，回退直通", dxbc_path.display(), src_path.display());
    None
}

/// 加载内嵌源码着色器（blur）：有预编译 DXBC 就直接用，否则运行时编译源码。
fn load_shader(device: &ID3D11Device, name: &str, src: &str) -> Result<ID3D11ComputeShader> {
    let dxbc_path = shader_dir().join(format!("{name}.dxbc"));
    if dxbc_path.exists() {
        match std::fs::read(&dxbc_path) {
            Ok(bytes) => unsafe {
                let mut cs: Option<ID3D11ComputeShader> = None;
                device.CreateComputeShader(&bytes, None, Some(&mut cs))?;
                crate::logln!("[protector] 加载预编译 {name}.dxbc（{} 字节）", bytes.len());
                return Ok(cs.unwrap());
            },
            Err(e) => {
                crate::logln!("[protector] 读取 {name}.dxbc 失败：{e}，退回运行时编译");
            }
        }
    }
    compile_cs(device, src)
}

/// 本机 D3D11CreateDevice(None, ...) 直接报 E_INVALIDARG，必须先枚举 adapter 再传入。
/// 先试 adapter0，失败再退回 None。
pub fn create_device_on_adapter() -> Result<ID3D11Device> {
    unsafe {
        let factory: IDXGIFactory = CreateDXGIFactory1()?;
        if let Ok(adapter) = factory.EnumAdapters(0) {
            let mut dev: Option<ID3D11Device> = None;
            if D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE(std::ptr::null_mut()),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
            .is_ok()
            {
                if let Some(d) = dev {
                    return Ok(d);
                }
            }
        }
        let mut dev: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE(std::ptr::null_mut()),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )?;
        Ok(dev.unwrap())
    }
}

/// 把需要随分发包发布的着色器编译成 DXBC 写到指定目录（生成分发版本用）。
/// 只预编译 protect：它的源码不在公开仓库，必须靠 DXBC 分发。
/// dim 与 blur 都不预编译：源码内嵌在可执行文件里，运行时直接编译，
/// 避免磁盘上过期产物覆盖源码编译结果。
pub fn precompile_all(dir: &std::path::Path) -> Result<()> {
    unsafe {
        let device = create_device_on_adapter()?;
        std::fs::create_dir_all(dir).map_err(|e| io_err_to_hresult(&e))?;
        let src_path = shader_source_dir().join("protect.hlsl");
        if src_path.exists() {
            let src = std::fs::read_to_string(&src_path).map_err(|e| io_err_to_hresult(&e))?;
            let bytes = compile_to_dxbc(&device, &src)?;
            std::fs::write(dir.join("protect.dxbc"), &bytes).map_err(|e| io_err_to_hresult(&e))?;
            crate::logln!("[precompile] protect -> {} ({} 字节)", dir.join("protect.dxbc").display(), bytes.len());
        } else {
            crate::logln!("[precompile] 未找到 protect.hlsl，跳过（算法着色器需从 Release 获取）");
        }
        Ok(())
    }
}

/// HLSL 源码编译成 DXBC 字节流
fn compile_to_dxbc(device: &ID3D11Device, src: &str) -> Result<Vec<u8>> {
    unsafe {
        let mut code: Option<ID3DBlob> = None;
        let mut errs: Option<ID3DBlob> = None;
        D3DCompile(
            src.as_ptr() as _,
            src.len(),
            None,
            None,
            None,
            windows::core::PCSTR(b"main\0".as_ptr()),
            windows::core::PCSTR(b"cs_5_0\0".as_ptr()),
            0,
            0,
            &mut code,
            Some(&mut errs),
        )
        .map_err(|e| {
            if let Some(eb) = errs {
                let ptr = eb.GetBufferPointer() as *const u8;
                let size = eb.GetBufferSize();
                let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr, size));
                crate::logln!("[shader] 编译失败 0x{:x}: {}", e.code().0, text);
            }
            e
        })?;
        let blob = code.unwrap();
        let ptr = blob.GetBufferPointer() as *const u8;
        let size = blob.GetBufferSize();
        Ok(std::slice::from_raw_parts(ptr, size).to_vec())
    }
}

fn compile_cs(device: &ID3D11Device, src: &str) -> Result<ID3D11ComputeShader> {
    unsafe {
        let bytes = compile_to_dxbc(device, src)?;
        let mut cs: Option<ID3D11ComputeShader> = None;
        device.CreateComputeShader(&bytes, None, Some(&mut cs))?;
        Ok(cs.unwrap())
    }
}
