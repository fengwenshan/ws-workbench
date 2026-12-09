# 后台预下载更新实施计划

关联设计：`docs/superpowers/specs/2026-12-02-background-update-download-design.md`

## Task 1：useUpdater 支持预下载与 ready 状态

- [x] `UpdateStatus` 增加 `ready`
- [x] 增加 `downloadedVersion`，下载成功时记录；`reset` / 切换通道时清空
- [x] 从 `installUpdate` 拆出 `downloadUpdate()`：只下载、推进度、成功置 `ready`
- [x] `checkUpdate` 成功后自动 `void downloadUpdate()`（开发构建、下载中、准备中除外）
- [x] `installUpdate` 在 `ready` 且版本一致时跳过下载；否则先下载再安装
- [x] `checkUpdate` 在下载 / 安装中直接返回，避免冲掉进度状态
- [x] 下载与安装拆成 `downloadUpdate()` + `installUpdate()`，后者复用前者

## Task 2：标题栏

- [x] 内测版徽标改为只在 `updateActionable` 时显示（没有更新不显示版本号）
- [x] 按钮文案：下载中显示 `正在下载 N%`，下载完 `重启更新`，安装中 `安装中…`，失败 `重试`
- [x] 点击逻辑：`ready` / `error` / `available` 都走安装前的 VPN 确认；`installed` 直接重启

## Task 3：设置页

- [x] 进度条覆盖 `ready`（100%）与 `installed`
- [x] 进度文案补「已下载，等待安装」「已安装，重启生效」
- [x] 主按钮：`ready` → `安装并重启`；`error` → `重试`
- [x] 安装提示按「已下载 / 仍需下载」区分
- [x] 顶部「重新检测」与自动补查在 `ready` 时跳过，避免把「重启更新」冲回下载中
- [x] 更新有 notes 时提供「发行说明」入口

## Task 4：文档

- [x] `docs/release.md` 自动更新章节改成「检查到即后台预下载」
- [x] `docs/features.md` 设置页更新说明同步
- [x] `docs/development.md` 开发版说明确认仍准确
- [x] 设计 / 计划文档状态已更新

## Task 5：验证

- [x] `pnpm build`
- [x] 重启应用，确认无更新时标题栏没有版本号徽标
- [ ] 用测试清单验证：自动下载、标题栏进度、设置页进度、点击直接安装
  - 已用隔离测试清单确认「检查到 1.0.27 后自动触发下载」，但测试进程处在低完整性沙箱，
    `app_cache_dir` 不可写，下载停在「创建缓存目录失败」；成功下载 / ready / 安装需在发布版实机复验
- [ ] 验证断网重试从断点续传
- [x] 把实机结果写进交付说明；未验证项明确标注
