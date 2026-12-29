//! Explicit desktop setup only. ZCode retains control of activation and grants.
use super::*;
use std::{fs, io::Write, path::PathBuf};
macro_rules! asset {
    ($p:literal) => {
        (
            $p,
            include_bytes!(concat!("../../../integrations/zcode/", $p)) as &[u8],
        )
    };
}
pub(super) const MARKET: &[(&str, &[u8])] = &[
    asset!(".claude-plugin/marketplace.json"),
    asset!("plugins/agenthub-zcode/.zcode-plugin/plugin.json"),
    asset!("plugins/agenthub-zcode/extension.mjs"),
    asset!("plugins/agenthub-zcode/transport.mjs"),
    asset!("plugins/agenthub-zcode/interactions.mjs"),
    asset!("plugins/agenthub-zcode/review.mjs"),
    asset!("plugins/agenthub-zcode/sessions.mjs"),
];
pub(super) fn export() -> Result<PathBuf, String> {
    let dir = crate::ipc::location().map_err(|_| "无法访问 AgentHub 私有目录。")?;
    let dest = dir.join(format!("ZCode-{}", env!("CARGO_PKG_VERSION")));
    if dest.is_dir()
        && MARKET
            .iter()
            .all(|(p, b)| fs::read(dest.join(p)).ok().as_deref() == Some(*b))
    {
        return Ok(dest);
    }
    if dest.exists() {
        return Err(format!(
            "导出目录已有其他内容，请先备份并移走 {}",
            dest.display()
        ));
    }
    let tmp = dir.join(format!(".zcode-{}", random_id().ok_or("无法准备临时目录")?));
    fs::create_dir(&tmp).map_err(|_| "无法准备插件目录")?;
    let written = (|| -> std::io::Result<()> {
        for (p, bytes) in MARKET {
            let file = tmp.join(p);
            fs::create_dir_all(file.parent().unwrap())?;
            let mut out = fs::File::create_new(file)?;
            out.write_all(bytes)?;
            out.sync_all()?;
        }
        fs::rename(&tmp, &dest)
    })();
    if written.is_err() {
        let _ = fs::remove_dir_all(tmp);
        return Err("无法导出 ZCode 扩展，请检查目录权限。".into());
    }
    Ok(dest)
}
pub(in crate::bridge) fn setup(data: &Value) -> Result<Value, String> {
    {
        let h = guard();
        if h.stopping || h.testing {
            return Err("请先退出演示。".into());
        }
        if h.desktop.sending() {
            return Err("请等待当前消息的回执。".into());
        }
    }
    let mut path = None;
    let text = match string(data, "action") {
        "installCodexHook" => crate::codex::external::setup::configure(true)?,
        "removeCodexHook" => crate::codex::external::setup::configure(false)?,
        "installAgyReview" => crate::sidecar::install_review()?,
        "removeAgyReview" => crate::sidecar::remove_review()?,
        "installZReview" => zconfig::configure(true)?,
        "removeZReview" => zconfig::configure(false)?,
        "installAgy" => crate::sidecar::install()?,
        "removeAgy" => crate::sidecar::uninstall()?,
        "installZInline" => zinline::configure(true)?,
        "removeZInline" => zinline::configure(false)?,
        "exportZcode" => {
            path = Some(export()?.to_string_lossy().into_owned());
            "请在 ZCode 插件市场添加此本地目录，安装 AgentHub 扩展，允许会话读写并重新加载扩展。"
                .into()
        }
        _ => return Err("未知接入操作".into()),
    };
    let installed = crate::sidecar::installed();
    let codex_hook = crate::codex::external::setup::installed();
    let review = crate::sidecar::review_installed();
    let zreview = zconfig::installed();
    let zreply = zconfig::reply_installed();
    let inline = zinline::installed();
    mutate(|h| {
        h.desktop.installed = installed;
        h.desktop.codex_hook = codex_hook;
        h.desktop.agy_review = review;
        if h.desktop.z_review != zreview {
            h.items
                .retain(|_, e| e.row["agent"] != ZC || e.row["interactionId"].is_null());
        }
        h.desktop.z_review = zreview;
        h.desktop.set_zreply(zreply);
        h.desktop.z_inline = inline;
        if let Some(s) = &path {
            h.desktop.exported = s.clone()
        }
        if string(data, "action") == "removeAgy" {
            h.desktop.peers.remove(AG);
            h.desktop.reports.remove(AG);
        }
        h.changed()
    });
    let mut reply = json!({"ok":true,"message":text});
    if let Some(s) = path {
        reply["path"] = json!(s)
    }
    Ok(reply)
}
