#!/usr/bin/env python3
"""Preview or install opt-in local AgentHub status hooks. Python 3.9+, no packages."""
import argparse
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import time

FILES = {
    "trae": ".trae/hooks.json",
    "traecn": ".trae-cn/hooks.json",
    "traecli": ".trae/cli/hooks.json",
    "kiro": ".kiro/hooks/agenthub.json",
    "qoderwork": ".qoderwork/settings.json",
    "qwenwork": ".qwenwork/settings.json",
    "devin": ".config/devin/config.json",
    "iflow": ".iflow/settings.json",
}


def events(client):
    names = ["UserPromptSubmit", "Stop"]
    if client in ("kiro", "traecli"):
        names.append("PermissionRequest")
    elif client in ("trae", "traecn", "qoderwork", "qwenwork"):
        names.append("Notification")
    return names


def executable(path, remove):
    path = Path(os.path.abspath(os.path.expanduser(path)))
    if path.name.endswith(".app"):
        path = path / "Contents/MacOS/agenthub-cli"
    if not remove and (not path.is_file() or not os.access(path, os.X_OK)):
        raise ValueError("找不到可执行的 AgentHub 文件")
    if path.name.lower() not in ("agenthub.exe", "agenthub-cli", "agenthub"):
        raise ValueError("请选择 AgentHub.app、agenthub-cli、agenthub 或 AgentHub.exe")
    # The host may use sh, cmd or PowerShell. Only a literal path and a known
    # host ID enter the command. Never interpolate project/agent event data.
    value = path.as_posix()
    if value.startswith("//") or not all(c.isalnum() or c in " ._-/():" for c in value):
        raise ValueError("请使用本机路径，只含文字、数字、空格、括号、点、短横线和下划线")
    prefix = "cmd.exe /d /c call " if os.name == "nt" else ""
    return prefix + '"' + value + '"'


def merge(data, client, runner, remove):
    if not isinstance(data, dict):
        raise ValueError("顶层必须是 JSON 对象")
    cmd = runner + " hook " + client
    action = {"type": "command", "command": cmd}
    kiro = client == "kiro"
    if kiro or client in ("trae", "traecn"):
        version = "v1" if kiro else 1
        if data.get("version", version) != version:
            raise ValueError("不兼容的 hooks 文件版本")
        if not remove:
            data["version"] = version
    hooks = data.get("hooks", [] if kiro else {})
    if not isinstance(hooks, list if kiro else dict):
        raise ValueError("hooks 字段类型不兼容")
    before = json.dumps(hooks, ensure_ascii=False)
    for event in events(client):
        if kiro:
            item = {"name": "AgentHub-" + event, "trigger": event, "action": action,
                    "timeout": 5, "enabled": True}
            groups = hooks
        else:
            item = {"hooks": [dict(action, timeout=5)]}
            groups = hooks.get(event, [])
        if not isinstance(groups, list):
            raise ValueError(event + " 不是列表，已保留原配置")
        if remove:
            had_entries = bool(groups)
            groups[:] = [g for g in groups if g != item]
            if not kiro and not groups and had_entries:
                hooks.pop(event)
        elif item not in groups:
            # Never change a user-edited action or silently turn a disabled one on.
            for g in groups:
                if not isinstance(g, dict):
                    raise ValueError("无法识别已有 Hook，已保留原配置")
                if kiro and g.get("name") == item["name"]:
                    raise ValueError("存在同名 Kiro Hook，请先核对原配置")
                if kiro and g.get("trigger") != event:
                    continue
                actions = [g.get("action")] if kiro else g.get("hooks", [])
                if not isinstance(actions, list):
                    raise ValueError("已有 Hook 组格式不兼容")
                if any(isinstance(a, dict) and str(a.get("command", "")).endswith(" hook " + client)
                       for a in actions):
                    raise ValueError("已有其他路径或自定义 AgentHub Hook，请先核对或移除")
            groups.append(item)
            if not kiro:
                hooks[event] = groups
    if before != json.dumps(hooks, ensure_ascii=False):
        data["hooks"] = hooks
        return True
    return False


def strict_object(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError("配置存在重复字段，已保留原文件")
    return obj


def config_path(client, home):
    if client == "devin" and os.name == "nt" and home is None:
        base = Path(os.environ.get("APPDATA", ""))
        dest = base / "devin/config.json"
    else:
        base = home or Path.home()
        dest = base / FILES[client]
    if not base.is_absolute() or ".." in base.parts:
        raise ValueError("不支持相对配置路径")
    return dest


def original(path):
    for part in [*reversed(path.parents), path]:
        try:
            info = part.lstat()
        except FileNotFoundError:
            return None
        if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & 0x400:
            raise ValueError("不跟随链接或重解析点")
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > 4 * 1024 * 1024:
        raise ValueError("不支持此类文件或配置超过 4 MiB")
    return path.read_bytes()


def change(path, client, runner, remove, apply):
    raw = original(path)
    data = json.loads(raw.decode("utf-8-sig"), object_pairs_hook=strict_object) if raw is not None else {}
    if not merge(data, client, runner, remove):
        return "未变更"
    payload = (json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode()
    if not apply:
        return "将移除" if remove else "将接入"
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    if original(path) != raw:
        raise ValueError("配置被其他程序更新，请稍后重试")
    status = "已移除" if remove else "已接入"
    if raw is not None:
        backup = path.with_name(path.name + ".agenthub-" + str(time.time_ns()) + ".bak")
        with os.fdopen(os.open(backup, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as out:
            out.write(raw)
            out.flush()
            os.fsync(out.fileno())
        status += "。原件备份 " + str(backup)
    temp = tempfile.NamedTemporaryFile(dir=path.parent, prefix=".agenthub-", delete=False)
    try:
        with temp:
            temp.write(payload)
            temp.flush()
            os.fsync(temp.fileno())
        if original(path) != raw:
            raise ValueError("配置被其他程序更新，请稍后重试")
        os.replace(temp.name, path)
    finally:
        Path(temp.name).unlink(missing_ok=True)
    return status


def self_test():
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        # Exercise command quoting separately from the OS temporary path.
        root = Path(base.anchor)
        run = executable(str(root / "测试 路径/AgentHub.app"), True)
        for client in FILES:
            path = config_path(client, base)
            assert change(path, client, run, False, False) == "将接入" and not path.exists()
            path.parent.mkdir(parents=True, exist_ok=True)
            content = {"custom": "保留", "hooks": [{"name": "other"}] if client == "kiro" else
                       {"Stop": [{"hooks": [{"type": "command", "command": "other"}]}]}}
            before = json.dumps(content).encode()
            path.write_bytes(before)
            change(path, client, run, False, True)
            assert change(path, client, run, False, True) == "未变更"
            assert path.read_bytes().count((" hook " + client + '"').encode()) == len(events(client))
            assert next(path.parent.glob(path.name + "*.bak")).read_bytes() == before
            change(path, client, run, True, True)
            assert change(path, client, run, True, True) == "未变更"
            restored = json.loads(path.read_bytes())
            assert restored["custom"] == "保留" and restored["hooks"] == content["hooks"]
            assert len(list(path.parent.glob(path.name + "*.bak"))) == 2
        for bad in ('bad"x', 'bad;cmd', 'bad%PATH%', '$(echo)', 'bad\ncmd'):
            try:
                executable(str(root / bad / "AgentHub.exe"), True)
            except ValueError:
                continue
            raise AssertionError("unsafe path accepted")
    print("PASS hook previews, merge, idempotence, backups, removal and command path validation")


def main():
    parser = argparse.ArgumentParser(description="AgentHub 原生状态通知，默认仅预览")
    parser.add_argument("--hub", help="AgentHub.app 或 AgentHub.exe 路径")
    parser.add_argument("--remove", action="store_true", help="移除当前程序路径对应的通知")
    parser.add_argument("--apply", action="store_true", help="执行变更，自动备份原文件")
    parser.add_argument("--self-test", action="store_true", help="仅在临时目录测试")
    parser.add_argument("clients", nargs="*", help=", ".join(FILES))
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if not args.hub or not args.clients or any(c not in FILES for c in args.clients):
        parser.error("指定 --hub 和至少一个客户端，支持 " + ", ".join(FILES))
    runner = executable(args.hub, args.remove)
    if not args.apply:
        print("仅预览，加 --apply 写入。命令前缀", runner)
    failed = False
    for client in dict.fromkeys(args.clients):
        try:
            path = config_path(client, None)
            print(client, path, change(path, client, runner, args.remove, args.apply))
        except (OSError, ValueError, RecursionError) as e:
            print(client, str(e), file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError) as error:
        sys.exit(str(error))
