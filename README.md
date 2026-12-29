# funfleet-cli

FunFleet 命令行入口，启动中心服务和各开发机上的执行服务。该组件随 FunFleet 联合工作区固定版本，当前属于早期开发预览。

## 使用

请从 [funfleet-dev](https://github.com/farfarfun/funfleet-dev) 递归检出所有组件，按照主仓库说明使用 GitHub Actions 构建的同一版本控制台和执行程序。开发机需预先安装并登录 Codex 或 Claude Code，控制台和执行端分别使用独立凭据。请仅接入可信机器和项目，避免将密钥写入仓库。

### 团队执行机

团队协作开发分支在专用 Linux 执行机上使用 `funfleet runner team /srv/repo`。先运行 `funfleet runner team --help` 查看用法。项目管理员在团队网页登记机器与绝对工作目录，执行机只使用该资源的独立凭据、本地离线镜像和专用模型配置。真人通过 Web 逐次审批。完整配置与恢复步骤见[团队试用手册](https://github.com/farfarfun/funfleet-dev/blob/development/team-collaboration/docs/010-team-setup.md#独立执行机)。该命令不包含在已发布的个人版 v0.1.0 中。

### Codex 单文件授权

设置可信 HTTPS 地址 `FUNFLEET_URL`。使用私有证书时设置 `FUNFLEET_CA_CERT` 指向 PEM 根证书。通过 `funfleet auth login` 登录默认空间所有者，或由凭据管理器提供 `FUNFLEET_TOKEN`。协作任务凭据不能批准写入。已有 Codex 会话所在的 Hub 和 Runner 均需开启写入，并通过执行机隔离探测。

在工作仓库外的私有目录保存指令和任务回执，使用完整会话 UUID 和仓库内相对文件名。以下操作只申请授权，`--id` 可选，用于以相同 UUID 重试原请求。

```bash
umask 077
funfleet codex write request "$THREAD" src/main.rs --model "$MODEL" --id "$REQUEST_ID" < instruction.txt > request.json
```

人工核对 `request.json` 中的任务 ID、代次、指令、模型、机器、目录、文件、基线提交、内容摘要及 `dirty` 标记。确认后从原文件批准。以下 `ID` 和 `GENERATION` 使用该回执的 `id` 和 `generation`。输出可能包含指令、文件名和变更内容，禁止转入共享日志。

```bash
funfleet codex write approve "$ID" --confirm < request.json
funfleet codex write get "$ID"
```

需要停止时运行 `funfleet codex write stop "$ID" "$GENERATION"`。进入 `review` 后运行 `funfleet codex write diff "$ID"`。核对漂移和差异后选择 `funfleet codex write keep "$ID" "$GENERATION"` 保留副本，或 `funfleet codex write discard "$ID" "$GENERATION"` 丢弃副本。两者均不覆盖原仓库。

超时后先用 `funfleet codex write list "$THREAD"` 或 `get` 核对状态。重复批准使用同一份已审阅回执。若范围或基线变化，重新申请并单独确认。状态为 `stopping` 或 `unknown` 时暂勿清理或重跑。

## 关于组织

FunFleet 由 FarFarFun 维护。项目列表见 https://github.com/farfarfun 。
