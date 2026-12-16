//! Explicit clipboard and file actions only. Always use the message source,
//! never Rich Edit markup or a synthesized export of surrounding messages.
use super::*;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::Win32::{
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::Controls::Dialogs::{
        CommDlgExtendedError, GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR,
        OFN_NOREADONLYRETURN, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    },
};

pub(super) unsafe fn copy(hwnd: HWND, text: &str) -> bool {
    if text.is_empty() || text.contains('\0') {
        return false;
    }
    const CF_UNICODETEXT: u32 = 13;
    let chars = wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
    let mem = GlobalAlloc(GMEM_MOVEABLE, size_of_val(chars.as_slice()));
    if mem.is_null() {
        return false;
    }
    let p = GlobalLock(mem);
    if p.is_null() {
        GlobalFree(mem);
        return false;
    }
    std::ptr::copy_nonoverlapping(chars.as_ptr(), p.cast::<u16>(), chars.len());
    GlobalUnlock(mem);
    if OpenClipboard(hwnd) == 0 {
        GlobalFree(mem);
        return false;
    }
    let ok = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, mem).is_null();
    CloseClipboard();
    if !ok {
        // SetClipboardData only takes ownership on success.
        GlobalFree(mem);
    }
    ok
}

pub(super) unsafe fn save_markdown(hwnd: HWND, reply: &str) -> Result<bool, String> {
    let mut name = vec![0u16; 32768];
    // Do not leak any part of the user's prompt into a filename.
    caption(&mut name, "AgentHub-回复.md");
    let filter = wide("Markdown 文档 (*.md)\0*.md\0");
    let title = wide("保存最近一条回复的 Markdown 原文");
    let ext = wide("md");
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: name.as_mut_ptr(),
        nMaxFile: name.len() as u32,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: ext.as_ptr(),
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_NOREADONLYRETURN
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if GetSaveFileNameW(&mut dialog) == 0 {
        return if CommDlgExtendedError() == 0 {
            Ok(false)
        } else {
            Err("无法打开保存窗口。".into())
        };
    }
    let end = name.iter().position(|&c| c == 0).ok_or("文件名过长。")?;
    let path = PathBuf::from(OsString::from_wide(&name[..end]));
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("md"))
    {
        return Err("请使用 .md 文件扩展名。".into());
    }
    std::fs::write(path, reply.as_bytes()).map_err(|e| format!("保存失败 · {e}"))?;
    Ok(true)
}
