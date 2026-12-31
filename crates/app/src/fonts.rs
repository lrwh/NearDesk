use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};
use std::path::PathBuf;

fn candidates() -> Vec<(PathBuf, u32)> {
    let mut list = Vec::new();
    if cfg!(target_os = "linux") {
        for name in ["Noto Sans CJK SC:lang=zh-cn", "sans:lang=zh-cn"] {
            if let Ok(output) = std::process::Command::new("fc-match")
                .args(["-f", "%{file}\t%{index}", name])
                .output()
                && let Some((path, index)) =
                    String::from_utf8_lossy(&output.stdout).split_once('\t')
                && let Ok(index) = index.parse()
            {
                list.push((path.into(), index));
            }
        }
    }
    for (path, index) in [
        ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2),
        (
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            2,
        ),
        ("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", 0),
        ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
        (
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            0,
        ),
        ("/usr/share/fonts/truetype/droid/DroidSansFallback.ttf", 0),
        ("/usr/share/fonts/truetype/msttcorefonts/msyh.ttc", 0),
        ("/System/Library/Fonts/PingFang.ttc", 0),
        ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
        ("/System/Library/Fonts/STHeiti Light.ttc", 0),
    ] {
        list.push((path.into(), index));
    }
    if let Some(root) = std::env::var_os("WINDIR") {
        for file in ["msyh.ttc", "msyh.ttf", "simhei.ttf"] {
            list.push((PathBuf::from(&root).join("Fonts").join(file), 0));
        }
    }
    list
}

fn probe(data: &[u8], preferred: u32) -> Option<u32> {
    let mut fallback = None;
    for i in std::iter::once(preferred).chain(0..ttf_parser::fonts_in_collection(data).unwrap_or(1))
    {
        let Ok(face) = ttf_parser::Face::parse(data, i) else {
            continue;
        };
        if !"简体中文远程控制连接码剪贴板"
            .chars()
            .all(|c| face.glyph_index(c).is_some())
        {
            continue;
        }
        if face
            .names()
            .into_iter()
            .filter_map(|n| n.to_string())
            .any(|s| s.contains("PingFangSC-Regular") || s.contains("NotoSansCJKsc-Regular"))
        {
            return Some(i);
        }
        fallback.get_or_insert(i);
    }
    fallback
}

pub fn install(ctx: &Context) {
    for (path, preferred) in candidates() {
        if let Ok(bytes) = std::fs::read(path)
            && let Some(index) = probe(&bytes, preferred)
        {
            let mut fonts = FontDefinitions::default();
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            fonts.font_data.insert("zh".into(), data.into());
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().push("zh".into());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
    tracing::warn!("未找到中文字体，请安装 Noto Sans CJK SC");
}

#[test]
fn detects_chinese_face() {
    assert_eq!(probe(b"broken", 0), None);
    if let Ok(bytes) = std::fs::read("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc") {
        assert_eq!(probe(&bytes, 0), Some(2));
    }
}
