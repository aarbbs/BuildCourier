# 在 Windows 上使用 BuildCourier

主机保留编辑器、源代码和 Codex。副机在自己的磁盘上执行项目命令，保留依赖和编译缓存。两端运行同一个 Rust 程序。

## 先在一台电脑试用

从 [Windows 工作流](https://github.com/aarbbs/BuildCourier/actions/workflows/windows.yml) 选择主分支成功的构建，下载 BuildCourier-windows-x64。解开外层压缩包，核对内层 ZIP 与同名 `.sha256` 文件后再解压。在解压目录使用 PowerShell 运行以下命令。

```powershell
.\buildcourier.exe --local --project examples\hello run build
.\buildcourier.exe --local --project examples\hello run check
.\buildcourier.exe web
```

打开 [构建监视器](http://127.0.0.1:8731/)。按 Ctrl+C 关闭服务。示例使用 Windows PowerShell 自带的 Add-Type 编译 C#，可用来检查安装和传输流程。

可以只保留 EXE，也可以运行 `.\install.ps1` 安装到当前用户目录。加上 `-AddToPath` 才会修改个人 PATH。卸载时先停止监视器，再移除安装目录里的程序和自己添加的 PATH 条目。保留构建数据，等确认无需复用时自行清理。

## 接入副机

1. 按照 [Windows OpenSSH 文档](https://learn.microsoft.com/zh-cn/windows-server/administration/openssh/openssh_install_firstuse) 准备主机客户端和副机服务器。使用单独的普通账号，只允许可信主机访问。副机按项目需要安装编译器、SDK 和依赖。
2. 在主机配置 SSH 别名和密钥，独立核对副机的主机公钥。确认 `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes build-pc hostname` 能直接返回副机名称，SFTP 也能使用。将示例里的 `build-pc` 换成自己的别名。
3. 运行下面的命令。`connect` 会把同一份 EXE 部署到副机，升级后重新执行即可。副机默认目录是 SSH 账号初始目录下的 `BuildCourier`，需要换盘时先创建仅构建账号和管理员可写的专用目录，然后在 `connect` 后加 `--remote-root F:/BuildCourier`。

```powershell
.\buildcourier.exe connect build-pc
.\buildcourier.exe --project examples\hello plan
.\buildcourier.exe --project examples\hello run build
.\buildcourier.exe --project examples\hello run check
.\buildcourier.exe web --remote
```

在主机打开同一个本地网址即可查看副机的任务。页面只读，每 1.5 秒刷新。可按状态筛选，点开单次任务查看构建阶段、实际耗时、日志尾部和产物校验值。页面不会在局域网公开。副机如果已有权限合适的登录会话，也可以在副机执行 `buildcourier.exe --home F:\BuildCourier web` 直接查看。

## 接入 IDE 与 Codex

把 `buildcourier.exe` 和参数 `run build` 加到 IDE 的外部工具或任务里，工作目录设为项目根目录。项目配置可放在仓库中，也可以从外部指定。下例使用 VS Code 的 `.vscode/tasks.json`，要求当前用户 PATH 中已有 BuildCourier。

```json
{
  "version": "2.0.0",
  "tasks": [
    {
      "label": "BuildCourier",
      "type": "process",
      "command": "buildcourier.exe",
      "args": ["run", "build"],
      "group": "build",
      "problemMatcher": []
    }
  ]
}
```

在项目中先执行 `buildcourier init`，按实际文件修改生成的 Cargo 模板。名称会决定副机的缓存目录，同一副机上的不同项目或分支工作区应使用不同名称。先用 `plan` 检查同步清单，确认不含敏感信息。其他语言请参考 [示例](../examples)。

Codex 可以通过同一条 CLI 调用。建议把输出重定向至本机文件，成功时只处理耗时和结果，失败时再读取相关日志。`--json` 提供结构化结果，含最近的日志。模型读取的文本量仍会影响 token 消耗。

## 常见问题

- 副机上的 Rust MSVC 项目通常需要 Visual Studio C++ Build Tools 和 Windows SDK，用于原生依赖、链接和资源编译。无需安装完整 IDE。BuildCourier 自身的便携包已静态链接运行库。
- 无改动时仍执行项目命令，编译器决定是否复用缓存。源文件和已有产物按内容比较。传输统计只计算文件内容，不包含 SSH、日志和清单开销。
- 需要 Windows 用户加密、桌面、GPU 或交互操作的测试可能受 SSH 登录环境限制。先在可用的授权会话中验证。不要为此给构建账号提升管理员权限。
- 失败后请检查进程退出码和 `runs` 目录下的日志。断开连接后可重新发起任务。项目锁尚未释放时先等待上一轮结束。完整边界见 [架构说明](architecture.md)。
