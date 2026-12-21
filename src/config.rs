//! 效果配置：只保存开关和参数，不包含任何算法公式。
//! 文件位置：%LOCALAPPDATA%/Pingfeng/config.toml
//! 启动时读取（不存在则写入默认值），运行中每帧检查修改时间实现热重载。
use serde::Deserialize;

pub const CONFIG_DIR_NAME: &str = "Pingfeng";
pub const CONFIG_FILE_NAME: &str = "config.toml";

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub version: u32,
    pub brightness: BrightnessCfg,
    pub shader: ShaderCfg,
    pub blur: BlurCfg,
    pub checkerboard: CheckerboardCfg,
    pub pixel: PixelCfg,
    pub zorder: ZorderCfg,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 1,
            brightness: BrightnessCfg::default(),
            shader: ShaderCfg::default(),
            blur: BlurCfg::default(),
            checkerboard: CheckerboardCfg::default(),
            pixel: PixelCfg::default(),
            zorder: ZorderCfg::default(),
        }
    }
}

/// 整体亮度系数：0..=1，1.0 表示不变暗
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BrightnessCfg {
    pub enabled: bool,
    pub level: f32,
    /// 亮度档位数组：Ctrl+Alt+B 循环切换用，逐项限制在 0.05..=1.0
    #[serde(default = "default_levels")]
    pub levels: Vec<f32>,
    /// 档位切换过渡时长，单位毫秒，限制在 0..=5000
    #[serde(default = "default_transition_ms")]
    pub transition_ms: u32,
}
impl Default for BrightnessCfg {
    fn default() -> Self {
        Self { enabled: true, level: 0.66, levels: default_levels(), transition_ms: default_transition_ms() }
    }
}

fn default_levels() -> Vec<f32> { vec![1.0, 0.66, 0.33] }
fn default_transition_ms() -> u32 { 200 }

/// 着色器选择：name 为内置算法名（dim/protect），path 可选自定义着色器路径
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ShaderCfg {
    pub name: String,
    pub path: Option<String>,
}
impl Default for ShaderCfg {
    fn default() -> Self { Self { name: default_shader_name(), path: None } }
}
fn default_shader_name() -> String { "dim".into() }

/// 高斯模糊：棋盘格效果依赖它提供的模糊目标图
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BlurCfg {
    pub enabled: bool,
    pub sigma: f32,
}
impl Default for BlurCfg {
    fn default() -> Self { Self { enabled: true, sigma: 8.0 } }
}

/// 棋盘格互补色：论文 Algorithm 1
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CheckerboardCfg {
    pub enabled: bool,
    pub grid: u32,
}
impl Default for CheckerboardCfg {
    fn default() -> Self { Self { enabled: true, grid: 1 } }
}

/// 黑白抖动网点：与棋盘格互斥（同时开启时棋盘格优先）
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PixelCfg {
    pub enabled: bool,
    pub size: u32,
}
impl Default for PixelCfg {
    fn default() -> Self { Self { enabled: false, size: 2 } }
}

/// 顶层置顶重申：事件合并窗口与备用定时器间隔，单位毫秒
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ZorderCfg {
    pub enabled: bool,
    pub coalesce_ms: u32,
    pub fallback_interval_ms: u32,
}
impl Default for ZorderCfg {
    fn default() -> Self { Self { enabled: true, coalesce_ms: 100, fallback_interval_ms: 1000 } }
}

pub fn config_path() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .unwrap_or_else(|| std::env::temp_dir().into_os_string());
    std::path::PathBuf::from(base)
        .join(CONFIG_DIR_NAME)
        .join(CONFIG_FILE_NAME)
}

/// f32 输出保留整数形式：1.0 打印为 "1.0" 而不是 "1"
fn fmt_level(v: f32) -> String {
    let s = v.to_string();
    if s.contains(['.', 'e', 'E']) { s } else { format!("{s}.0") }
}

pub fn default_toml() -> String {
    let d = AppConfig::default();
    let mut s = String::new();
    s.push_str("# Pingfeng 效果配置：只含开关和参数，不含算法公式\n");
    s.push_str("# 修改后保存即可，程序每秒检测一次并自动应用\n");
    s.push_str("\n");
    s.push_str("version = 1\n");
    s.push_str("\n");
    s.push_str("[brightness]\n");
    s.push_str(&format!("enabled = {}", d.brightness.enabled));
    s.push_str("\n");
    s.push_str(&format!("level = {}", d.brightness.level));
    s.push_str("\n");
    let levels = d.brightness.levels.iter()
        .map(|v| fmt_level(*v))
        .collect::<Vec<_>>()
        .join(", ");
    s.push_str(&format!("levels = [{levels}]"));
    s.push_str("\n");
    s.push_str(&format!("transition_ms = {}", d.brightness.transition_ms));
    s.push_str("\n\n");
    s.push_str("[shader]\n");
    s.push_str("# name 可选 dim / protect；path 可选，填写自定义着色器路径\n");
    s.push_str(&format!("name = \"{}\"", d.shader.name));
    s.push_str("\n\n");
    s.push_str("[blur]\n");
    s.push_str(&format!("enabled = {}", d.blur.enabled));
    s.push_str("\n");
    s.push_str(&format!("sigma = {}", d.blur.sigma));
    s.push_str("\n\n");
    s.push_str("[checkerboard]\n");
    s.push_str(&format!("enabled = {}", d.checkerboard.enabled));
    s.push_str("\n");
    s.push_str(&format!("grid = {}", d.checkerboard.grid));
    s.push_str("\n\n");
    s.push_str("[pixel]\n");
    s.push_str(&format!("enabled = {}", d.pixel.enabled));
    s.push_str("\n");
    s.push_str(&format!("size = {}", d.pixel.size));
    s.push_str("\n\n");
    s.push_str("[zorder]\n");
    s.push_str(&format!("enabled = {}\n", d.zorder.enabled));
    s.push_str(&format!("coalesce_ms = {}\n", d.zorder.coalesce_ms));
    s.push_str(&format!("fallback_interval_ms = {}\n", d.zorder.fallback_interval_ms));
    s
}

/// 读取配置；文件不存在则写入默认值。返回（配置，警告列表）。
pub fn load_or_create(path: &std::path::Path) -> (AppConfig, Vec<String>) {
    let mut warnings = Vec::new();
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => {
            let dir = path.parent().unwrap_or(std::path::Path::new("."));
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(path, default_toml());
            crate::logln!("[config] 未找到配置，已写入默认 {}", path.display());
            return (AppConfig::default(), warnings);
        }
    };
    let cfg = match toml::from_str::<AppConfig>(&text) {
        Ok(c) => c,
        Err(e) => {
            warnings.push(format!("配置解析失败，使用默认值: {e}"));
            return (AppConfig::default(), warnings);
        }
    };
    let mut cfg = cfg;
    validate(&mut cfg, &mut warnings);
    (cfg, warnings)
}

/// 校验并修正配置值：非有限值用默认值替换，越界值 clamp，修正原因写入 warnings
fn validate(cfg: &mut AppConfig, warnings: &mut Vec<String>) {
    cfg.blur.sigma = cfg.blur.sigma.clamp(0.5, 64.0);
    cfg.checkerboard.grid = cfg.checkerboard.grid.clamp(1, 32);
    cfg.pixel.size = cfg.pixel.size.clamp(1, 32);
    if !cfg.brightness.level.is_finite() {
        cfg.brightness.level = BrightnessCfg::default().level;
        warnings.push("brightness.level 不是有限值，已用默认值 0.66".into());
    }
    cfg.brightness.level = cfg.brightness.level.clamp(0.05, 1.0);
    if cfg.brightness.levels.is_empty() {
        cfg.brightness.levels = default_levels();
        warnings.push("brightness.levels 为空，已用默认档位 [1.0, 0.66, 0.33]".into());
    } else if cfg.brightness.levels.iter().any(|v| !v.is_finite()) {
        cfg.brightness.levels = default_levels();
        warnings.push("brightness.levels 含非有限值，已用默认档位 [1.0, 0.66, 0.33]".into());
    } else {
        for lv in cfg.brightness.levels.iter_mut() {
            *lv = lv.clamp(0.05, 1.0);
        }
    }
    cfg.zorder.coalesce_ms = cfg.zorder.coalesce_ms.clamp(0, 60_000);
    cfg.zorder.fallback_interval_ms = cfg.zorder.fallback_interval_ms.clamp(1, 60_000);
    cfg.brightness.transition_ms = cfg.brightness.transition_ms.clamp(0, 5000);
    if cfg.shader.name != "dim" && cfg.shader.name != "protect" {
        warnings.push(format!(
            "shader.name = {:?} 无效（仅支持 dim/protect），已回退 dim",
            cfg.shader.name
        ));
        cfg.shader.name = "dim".into();
    }
    if cfg.checkerboard.enabled && !cfg.blur.enabled {
        cfg.blur.enabled = true;
        warnings.push("棋盘格依赖模糊，已自动开启 blur.enabled".into());
    }
}

pub fn file_mtime(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试临时文件路径：放在 target/test-tmp 下（构建目录，不进仓库）
    fn test_config_path(tag: &str) -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp");
        std::fs::create_dir_all(&dir).expect("创建测试目录失败");
        dir.join(format!("config_{tag}_{:?}.toml", std::thread::current().id()))
    }

    /// 把 TOML 文本写入临时文件后走 load_or_create，返回（配置，警告列表）
    fn load_text(text: &str, tag: &str) -> (AppConfig, Vec<String>) {
        let path = test_config_path(tag);
        std::fs::write(&path, text).expect("写入测试配置失败");
        let result = load_or_create(&path);
        let _ = std::fs::remove_file(&path);
        result
    }

    /// 首次生成：文件不存在时写入的默认配置文本包含新字段
    #[test]
    fn config_first_generation_contains_new_fields() {
        let path = test_config_path("first_gen");
        let _ = std::fs::remove_file(&path);
        let (cfg, warnings) = load_or_create(&path);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("name = \"dim\""), "缺少 shader.name：{text}");
        assert!(text.contains("levels = [1.0, 0.66, 0.33]"), "缺少 levels：{text}");
        assert!(text.contains("transition_ms = 200"), "缺少 transition_ms：{text}");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.shader.name, "dim");
        assert_eq!(cfg.shader.path, None);
        assert_eq!(cfg.brightness.levels, vec![1.0, 0.66, 0.33]);
        assert_eq!(cfg.brightness.transition_ms, 200);
        let _ = std::fs::remove_file(&path);
    }

    /// 生成的默认文本可被解析回默认值
    #[test]
    fn config_default_toml_roundtrip() {
        let t = default_toml();
        let parsed: AppConfig = toml::from_str(&t).expect("默认配置文本解析失败");
        assert_eq!(parsed.shader.name, "dim");
        assert_eq!(parsed.brightness.levels, vec![1.0, 0.66, 0.33]);
        assert_eq!(parsed.brightness.transition_ms, 200);
    }

    /// 旧配置文件缺 [shader] 段与新字段：全部落到默认值，不产生警告
    #[test]
    fn config_legacy_file_without_shader_section_uses_defaults() {
        let (cfg, warnings) = load_text(
            "version = 1\n\n[brightness]\nenabled = true\nlevel = 0.5\n", "legacy");
        assert_eq!(cfg.shader.name, "dim");
        assert_eq!(cfg.shader.path, None);
        assert_eq!(cfg.brightness.levels, vec![1.0, 0.66, 0.33]);
        assert_eq!(cfg.brightness.transition_ms, 200);
        assert_eq!(cfg.brightness.level, 0.5);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// levels 为空数组：回退默认档位并打警告
    #[test]
    fn config_empty_levels_falls_back_to_default() {
        let (cfg, warnings) = load_text(
            "[brightness]\nenabled = true\nlevel = 0.5\nlevels = []\n", "empty_levels");
        assert_eq!(cfg.brightness.levels, vec![1.0, 0.66, 0.33]);
        assert!(warnings.iter().any(|w| w.contains("levels")), "{warnings:?}");
    }

    /// level 与档位越界：clamp 到 0.05..1.0，transition_ms clamp 到 5000
    #[test]
    fn config_out_of_range_values_are_clamped() {
        let (cfg, warnings) = load_text(
            "[brightness]\nlevel = 5.0\nlevels = [2.0, -3.0, 0.5]\ntransition_ms = 99999\n", "clamp");
        assert_eq!(cfg.brightness.level, 1.0);
        assert_eq!(cfg.brightness.levels, vec![1.0, 0.05, 0.5]);
        assert_eq!(cfg.brightness.transition_ms, 5000);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// 自定义档位数组原样保留（限幅范围内）
    #[test]
    fn config_custom_levels_are_preserved() {
        let (cfg, _) = load_text(
            "[brightness]\nlevels = [0.9, 0.4]\ntransition_ms = 350\n[shader]\nname = \"protect\"\n",
            "custom");
        assert_eq!(cfg.brightness.levels, vec![0.9, 0.4]);
        assert_eq!(cfg.brightness.transition_ms, 350);
        assert_eq!(cfg.shader.name, "protect");
    }

    /// level 与档位为 NaN/Inf：TOML 表达不了非有限数，直接构造后走 validate
    #[test]
    fn config_non_finite_values_replaced_with_defaults() {
        let mut cfg = AppConfig::default();
        cfg.brightness.level = f32::NAN;
        cfg.brightness.levels = vec![f32::NAN, f32::INFINITY, 0.5];
        let mut warnings = Vec::new();
        validate(&mut cfg, &mut warnings);
        assert_eq!(cfg.brightness.level, 0.66);
        assert_eq!(cfg.brightness.levels, vec![1.0, 0.66, 0.33]);
        assert!(warnings.iter().any(|w| w.contains("level 不是有限值")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("levels 含非有限值")), "{warnings:?}");
        // 单个 Inf 档位同样整体回退默认
        let mut cfg2 = AppConfig::default();
        cfg2.brightness.levels = vec![f32::NEG_INFINITY];
        let mut warnings2 = Vec::new();
        validate(&mut cfg2, &mut warnings2);
        assert_eq!(cfg2.brightness.levels, vec![1.0, 0.66, 0.33]);
    }

    /// transition_ms 为 0 或超过 5000：分别保留与 clamp
    #[test]
    fn config_transition_ms_clamped_to_bounds() {
        let (cfg, _) = load_text("[brightness]\ntransition_ms = 0\n", "t_zero");
        assert_eq!(cfg.brightness.transition_ms, 0);
        let (cfg, _) = load_text("[brightness]\ntransition_ms = 5000\n", "t_max");
        assert_eq!(cfg.brightness.transition_ms, 5000);
        let (cfg, _) = load_text("[brightness]\ntransition_ms = 5001\n", "t_over");
        assert_eq!(cfg.brightness.transition_ms, 5000);
    }

    /// shader.name 为空或未知值：回退 dim 并打警告；dim/protect 原样保留
    #[test]
    fn config_invalid_shader_name_falls_back_to_dim() {
        let (cfg, warnings) = load_text("[shader]\nname = \"\"\n", "name_empty");
        assert_eq!(cfg.shader.name, "dim");
        assert!(warnings.iter().any(|w| w.contains("shader.name")), "{warnings:?}");
        let (cfg, warnings) = load_text("[shader]\nname = \"bogus\"\n", "name_unknown");
        assert_eq!(cfg.shader.name, "dim");
        assert!(warnings.iter().any(|w| w.contains("shader.name")), "{warnings:?}");
        let (cfg, warnings) = load_text("[shader]\nname = \"dim\"\n", "name_dim");
        assert_eq!(cfg.shader.name, "dim");
        assert!(warnings.is_empty(), "{warnings:?}");
        let (cfg, _) = load_text("[shader]\nname = \"protect\"\n", "name_protect");
        assert_eq!(cfg.shader.name, "protect");
    }

    /// level = 1.0 原样保留，不触发警告
    #[test]
    fn config_level_one_is_kept() {
        let (cfg, warnings) = load_text("[brightness]\nlevel = 1.0\n", "level_one");
        assert_eq!(cfg.brightness.level, 1.0);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// brightness.enabled = false：开关保留，其余字段照常取默认
    #[test]
    fn config_brightness_disabled_still_validated() {
        let (cfg, _) = load_text("[brightness]\nenabled = false\n", "disabled");
        assert!(!cfg.brightness.enabled);
        assert_eq!(cfg.brightness.levels, vec![1.0, 0.66, 0.33]);
        assert_eq!(cfg.brightness.transition_ms, 200);
    }
}