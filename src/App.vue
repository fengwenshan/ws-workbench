<script setup lang="ts">
import { ref, computed, nextTick, onMounted, onUnmounted, watch, provide } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Modal, Checkbox, ConfigProvider, message, Form, FormItem, Input, Button, Segmented } from "ant-design-vue";
import type { FormInstance } from "ant-design-vue";
import zhCN from "ant-design-vue/es/locale/zh_CN";
import { useConfig } from "@/composables/useConfig";
import { usePack } from "@/composables/usePack";
import { useUpdater } from "@/composables/useUpdater";
import { useVpn } from "@/composables/useVpn";
import { useLanShareUnread } from "@/composables/useLanShareUnread";
import { useWhatsNew } from "@/composables/useWhatsNew";
import { useWorkbenchLayout, PANE_RESIZE_KEY } from "@/composables/useWorkbenchLayout";
import { useEntitySelection } from "@/composables/useEntitySelection";
import { useProjectForm, type CreateTab } from "@/composables/useProjectForm";
import { useDeleteConfirm } from "@/composables/useDeleteConfirm";
import { initPlatform, platform } from "@/platform";
import { useTheme } from "@/composables/useTheme";
import PaneResizer from "@/components/PaneResizer.vue";
import { buildAntdTheme } from "@/theme/antdTheme";
import appIcon from "@/assets/app-icon.png";
import type {
  AttachmentMeta,
  EntityKind,
  ProjectConfig,
  QuickAttachmentItem,
  QuickPaletteChoose,
  QuickProjectItem,
  VcsInfo,
} from "@/types";
import ProjectList from "@/components/ProjectList.vue";
import GroupDetail from "@/components/GroupDetail.vue";
import ProjectDetail from "@/components/ProjectDetail.vue";
import PackProgress from "@/components/PackProgress.vue";
import VpnPanel from "@/components/vpn/VpnPanel.vue";
import VpnStatusDot from "@/components/vpn/VpnStatusDot.vue";
import SettingsPanel from "@/components/settings/SettingsPanel.vue";
import CleanerPanel from "@/components/cleaner/CleanerPanel.vue";
import LanSharePanel from "@/components/lanshare/LanSharePanel.vue";
import WhatsNewPanel from "@/components/update/WhatsNewPanel.vue";
import QuickOpenPalette from "@/components/QuickOpenPalette.vue";
import AttachmentPreview from "@/components/AttachmentPreview.vue";
import { detectVcsMany } from "@/api/project";
import { getAppName, getAppVersion, isDevBuild, isPrereleaseBuild } from "@/api/app";
import { isOaVpnServer } from "@/api/oa";
import { revealPath } from "@/api/system";

/** 主题：mode 来自 useTheme，antd token 跟着解析结果切换（亮/暗） */
const { resolved: themeResolved } = useTheme();
const antdTheme = computed(() => buildAntdTheme(themeResolved.value === "dark"));

/** 标题栏上的应用名：开发构建带 -dev，发布版是 ws-workbench（由 Rust 侧按构建给出） */
const appName = ref("ws-workbench");
void getAppName().then((name) => {
  appName.value = name;
});

/** 开发构建时在标题栏更新按钮后面挂一个 dev 标签，一眼区分开发版和发布版 */
const devBuild = ref(false);
void isDevBuild().then((value) => {
  devBuild.value = value;
});

/** 当前安装的是内测版：标题栏更新按钮旁边挂 beta 标签，标签里带完整版本号 */
const isPrerelease = ref(false);
/** 当前安装的完整版本号（如 1.0.25-beta.2）；取不到时为空串 */
const appVersion = ref("");
const betaTagLabel = computed(() => (appVersion.value ? `beta v${appVersion.value}` : "beta"));
const betaTagTitle = computed(() => (appVersion.value ? `内测版 v${appVersion.value}` : "内测版"));

const {
  config,
  loading,
  loadConfig,
  saveConfig,
  addGroup,
  deleteGroup,
  renameGroup,
  updateGroup,
  reorderRoot,
  reorderProjects,
  moveProject,
  addProject,
  updateProject,
  deleteProject,
  findGroup,
  findProject,
  updateNote,
  setDefaultUploadDir,
  addAttachment,
  removeAttachment,
  renameAttachment,
  collectAttachments,
} = useConfig();

const { packing, progress, result: packResult, error: packError, pack } = usePack();

const {
  status: updateStatus,
  info: updateInfo,
  errorMessage: updateError,
  percentage: updatePercentage,
  developerMode,
  restarting: updateRestarting,
  checkUpdate,
  installUpdate,
  restartApp,
  setDeveloperMode,
  initDeveloperMode,
  startDailyCheck,
  stopDailyCheck,
} = useUpdater();

// VPN 与项目打包共用同一份 config.json，这里复用 useConfig 的 saveConfig 落盘
const vpn = useVpn(config, saveConfig);

// LANLink 未读红点：订阅后端 lan-share://unread（唯一事实源），不在这里遍历会话求和
const { unread: lanUnread } = useLanShareUnread();

// VPN 状态点：图标栏 VPN 图标右下角的连接指示
const vpnDotState = computed<"off" | "on" | "busy">(() => {
  if (vpn.isConnected) return "on";
  if (vpn.phaseBusy || vpn.connecting) return "busy";
  return "off";
});
// 工作台布局：工具切换、项目树尺寸与持久化
const {
  view,
  isMac,
  shortcutTitle,
  selectTool,
  openHome,
  openLanShare,
  paneWidth,
  treeCollapsed,
  vpnMenuCollapsed,
  cleanerMenuCollapsed,
  lanMenuCollapsed,
  settingsMenuCollapsed,
  startPaneResize,
  resetPaneWidth,
  onPaneResizerKeydown,
} = useWorkbenchLayout();

// 更新安装前写入的一次性标记：重启后进入「本次更新」页，展示后即清除
const { entry: whatsNew, load: loadWhatsNew, dismiss: dismissWhatsNew } = useWhatsNew();
let whatsNewChecked = false;

async function maybeShowWhatsNew() {
  if (whatsNewChecked) return;
  whatsNewChecked = true;
  await loadWhatsNew();
  if (whatsNew.value) view.value = "whats-new";
}

watch(loading, (value) => {
  if (!value) void maybeShowWhatsNew();
});

function closeWhatsNew() {
  dismissWhatsNew();
  // 不动 treeCollapsed：更新前树是收起的，回项目页也应该保持收起
  view.value = "home";
}

// 左栏宽度与拖拽能力给各模块的 PaneResizer 共用，切工具时宽度保持一致
provide(PANE_RESIZE_KEY, {
  start: startPaneResize,
  keydown: onPaneResizerKeydown,
  reset: resetPaneWidth,
});

// 左侧没有模块栏时（收起的项目树 / VPN 列表 / 系统 / LANLink / 设置 模块栏），rail 自己就是整张卡片，四角都要圆
const railSolo = computed(
  () =>
    view.value === "whats-new" ||
    (view.value === "home" && treeCollapsed.value) ||
    (view.value === "proxy" && vpnMenuCollapsed.value) ||
    (view.value === "cleaner" && cleanerMenuCollapsed.value) ||
    (view.value === "lanshare" && lanMenuCollapsed.value) ||
    (view.value === "settings" && settingsMenuCollapsed.value),
);

// Risen OA 插件只在存在 vpn.risencn.com:1218 配置时显示；连接状态不影响
const oaVpnConfigured = computed(() =>
  config.value.vpn_profiles.some((profile) => isOaVpnServer(profile.server)),
);

// Windows 使用自绘标题栏；macOS 仍用系统红绿灯，Linux 保留系统边框
const isWindows = computed(() => platform.is_windows);

// 分组 / 项目选中状态
const {
  selection,
  selectedId,
  selectedGroup,
  selectedProject,
  ensureSelection,
  handleSelect,
} = useEntitySelection(config, loading);

// 新建弹窗（分组 / 项目共用一个弹窗，顶部切类型）
const {
  showCreateModal,
  createTab,
  createTabsVisible,
  openCreateModal,
  switchCreateTab,
  newGroupName,
  handleAddGroup,
  newProjectName,
  newProjectSource,
  newProjectOutput,
  openAddForm,
  selectNewSource,
  selectNewOutput,
  handleAdd,
} = useProjectForm({
  addGroup,
  addProject,
  onProjectCreated: (project) => {
    selection.value = { kind: "project", id: project.id };
  },
});

const createTabOptions = [
  { label: "新建分组", value: "group" },
  { label: "新建项目", value: "project" },
];

// 弹窗交给 antd Form 校验，按顶部选中的类型走对应创建逻辑
const groupFormRef = ref<FormInstance | null>(null);
const projectFormRef = ref<FormInstance | null>(null);
const groupFormModel = computed(() => ({ name: newGroupName.value }));
const projectFormModel = computed(() => ({
  name: newProjectName.value,
  source: newProjectSource.value,
  output: newProjectOutput.value,
}));

async function submitCreate() {
  if (createTab.value === "group") {
    try {
      await groupFormRef.value?.validate();
    } catch {
      return;
    }
    await handleAddGroup();
    return;
  }
  try {
    await projectFormRef.value?.validate();
  } catch {
    return;
  }
  await handleAdd();
}

// 附件面板提示上传目录不可用时，跳到设置页去改
function handleOpenSettings() {
  selectTool("settings");
}

// ========== 快速搜索（⌘/Ctrl+P）：VS Code 式居中浮层 ==========
const quickOpenVisible = ref(false);

/** 把所有分组/项目的附件拍平，带上所属位置，供快速搜索展示与跳转 */
const quickItems = computed<QuickAttachmentItem[]>(() => {
  const out: QuickAttachmentItem[] = [];
  // 一级项目（不属于分组的项目）
  for (const project of config.value.projects ?? []) {
    for (const attachment of project.attachments ?? []) {
      out.push({
        ...attachment,
        entityKind: "project",
        entityId: project.id,
        entityPath: project.name,
      });
    }
  }
  for (const group of config.value.groups) {
    for (const attachment of group.attachments ?? []) {
      out.push({
        ...attachment,
        entityKind: "group",
        entityId: group.id,
        entityPath: group.name,
      });
    }
    for (const project of group.projects ?? []) {
      for (const attachment of project.attachments ?? []) {
        out.push({
          ...attachment,
          entityKind: "project",
          entityId: project.id,
          entityPath: `${group.name} / ${project.name}`,
        });
      }
    }
  }
  return out;
});

// 项目的 Git / SVN 地址不在配置里持久化，打开搜索时按源目录现查（只查一次，
// 源目录变了才重查）；结果回来前先按「无仓库信息」展示，不阻塞搜索。
type ProjectVcsCache = Record<string, { dir: string; info: VcsInfo }>;

const projectVcs = ref<ProjectVcsCache>({});
let projectVcsSeq = 0;

function allProjects(): Array<{ id: string; name: string; source_dir: string; groupName: string }> {
  const out: Array<{ id: string; name: string; source_dir: string; groupName: string }> = [];
  for (const project of config.value.projects ?? []) {
    out.push({
      id: project.id,
      name: project.name,
      source_dir: project.source_dir,
      groupName: "",
    });
  }
  for (const group of config.value.groups ?? []) {
    for (const project of group.projects ?? []) {
      out.push({
        id: project.id,
        name: project.name,
        source_dir: project.source_dir,
        groupName: group.name,
      });
    }
  }
  return out;
}

async function loadProjectVcs() {
  const seq = ++projectVcsSeq;
  const targets = allProjects().filter(
    (project) =>
      project.source_dir && projectVcs.value[project.id]?.dir !== project.source_dir,
  );
  if (targets.length === 0) return;
  try {
    const infos = await detectVcsMany(targets.map((project) => project.source_dir));
    if (seq !== projectVcsSeq) return;
    targets.forEach((project, index) => {
      const info = infos[index];
      if (info) projectVcs.value[project.id] = { dir: project.source_dir, info };
    });
  } catch {
    // 目录已不存在 / 没有 git、svn 命令：按「无仓库信息」处理，不影响搜索
  }
}

/** 快速搜索的项目结果：名称 + 分组路径 + Git/SVN 地址 */
const quickProjects = computed<QuickProjectItem[]>(() =>
  allProjects().map((project) => {
    const cached = projectVcs.value[project.id];
    const info = cached && cached.dir === project.source_dir ? cached.info : null;
    return {
      id: project.id,
      name: project.name,
      path: project.groupName ? `${project.groupName} / ${project.name}` : project.name,
      vcsType: info?.vcs_type ?? "none",
      vcsUrl: info?.url ?? "",
    };
  }),
);

function openQuickSearch() {
  quickOpenVisible.value = true;
  void loadProjectVcs();
}

function handleQuickKeydown(event: KeyboardEvent) {
  if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
  if (event.key.toLowerCase() !== "p") return;
  // 和 VS Code 一样：无论焦点在哪个输入框，⌘P 都拉起快速搜索
  event.preventDefault();
  openQuickSearch();
}

// ⌘P 快速搜索里选中的附件直接在应用内预览（走 wst-img 协议按需解密，不落临时文件）
const quickPreviewOpen = ref(false);
const quickPreviewMeta = ref<AttachmentMeta | null>(null);

function handleQuickChoose(result: QuickPaletteChoose) {
  quickOpenVisible.value = false;
  // 项目结果：直接跳到它所在的页面（附件预览只有附件才弹）
  if (result.kind === "project") {
    selection.value = { kind: "project", id: result.project.id };
    openHome();
    return;
  }
  const item = result.attachment;
  // 附件属于别的分组/项目时先切过去，关掉预览后看到的就是它所在的页面
  if (
    selection.value?.kind !== item.entityKind ||
    selection.value?.id !== item.entityId
  ) {
    selection.value = { kind: item.entityKind, id: item.entityId };
    openHome();
  }
  quickPreviewMeta.value = item;
  quickPreviewOpen.value = true;
}

/** 「打开方式 → DeepSeek」提示去设置时，切到设置页并定位资源卡片 */
function onOpenSettings(event: Event) {
  const detail = (event as CustomEvent<string>).detail;
  selectTool("settings");
  if (detail === "resources") {
    setTimeout(() => window.dispatchEvent(new CustomEvent("ws-focus-resources")), 50);
  }
}

onMounted(() => window.addEventListener("keydown", handleQuickKeydown));
onUnmounted(() => window.removeEventListener("keydown", handleQuickKeydown));
onMounted(() => window.addEventListener("ws-open-settings", onOpenSettings));
onUnmounted(() => window.removeEventListener("ws-open-settings", onOpenSettings));

// 托盘「消息」列表点了某条会话：后端发 lan-share://open-chat，主窗口切到 LANLink 页。
// 具体选中哪个会话由 useLanShareChat 监听同一事件处理（面板 v-show 常驻挂载）。
let lanShareOpenChatUnlisten: UnlistenFn | null = null;
// 任务栏红点被「点开」：主窗口回到前台时后端发 lan-share://attention，
// 只切到 LANLink 页，不定位具体某条消息。
let lanShareAttentionUnlisten: UnlistenFn | null = null;
onMounted(async () => {
  try {
    lanShareOpenChatUnlisten = await listen<{ peer_id: string }>(
      "lan-share://open-chat",
      () => openLanShare(),
    );
  } catch {
    // 非 Tauri 环境或事件注册失败时不阻塞界面
  }
  try {
    lanShareAttentionUnlisten = await listen("lan-share://attention", () => openLanShare());
  } catch {
    // 同上：拿不到事件时保持当前页面
  }
});
onUnmounted(() => {
  lanShareOpenChatUnlisten?.();
  lanShareOpenChatUnlisten = null;
  lanShareAttentionUnlisten?.();
  lanShareAttentionUnlisten = null;
});

// 新建分组 / 添加项目弹窗都是「先选目录、后弹窗」，打开后把焦点落到名称输入框（已带出目录名，全选便于直接改写）
const groupNameInputEl = ref<{ focus: () => void; select?: () => void } | null>(
  null,
);
const projectNameInputEl = ref<{ focus: () => void; select?: () => void } | null>(
  null,
);
watch(showCreateModal, async (open) => {
  if (open) await focusCreateInput();
});
watch(createTab, async () => {
  if (showCreateModal.value) await focusCreateInput();
});

// 打开弹窗后把焦点落到当前表单的名称输入框（名称在最上面）
async function focusCreateInput() {
  await nextTick();
  const target =
    createTab.value === "group" ? groupNameInputEl : projectNameInputEl;
  target.value?.focus();
  target.value?.select?.();
}

// 手动校验：输入时用当前值重新校验，填上后错误提示立即消失
watch(newGroupName, (value) => {
  if (!showCreateModal.value || !value.trim()) return;
  void nextTick(() =>
    groupFormRef.value?.validate(["name"]).catch(() => {}),
  );
});
watch(newProjectName, (value) => {
  if (!showCreateModal.value || !value.trim()) return;
  void nextTick(() =>
    projectFormRef.value?.validate(["name"]).catch(() => {}),
  );
});
watch(newProjectSource, (value) => {
  if (!showCreateModal.value || !value.trim()) return;
  void nextTick(() =>
    projectFormRef.value?.validate(["source"]).catch(() => {}),
  );
});

// 删除确认弹窗
const {
  deleteModalOpen,
  deleteWithFiles,
  deleteTarget,
  requestDeleteGroup,
  requestDeleteProject,
  confirmDelete,
} = useDeleteConfirm({
  findGroup,
  findProject,
  deleteGroup,
  deleteProject,
  collectAttachments,
  ensureSelection,
});

// 开发者模式来自 config，必须等配置加载完才能决定走哪条通道，
// 所以启动检查放在 loading 由 true 变 false 之后，避免先按稳定通道查一次。
let updaterInitialized = false;
async function initUpdater() {
  // 启动时只同步通道，不能走 setDeveloperMode：它会清掉「忽略此版本」，
  // 导致每次启动都把用户已经忽略的版本重新提示一遍。
  initDeveloperMode(config.value.developer_mode ?? false);
  appVersion.value = await getAppVersion();
  isPrerelease.value = await isPrereleaseBuild();
  // 开发构建一律不查：裸二进制装不了更新（Windows 上会把 dev 可执行文件覆盖成发布版）
  if (await isDevBuild()) return;
  await checkUpdate({ silent: true });
  startDailyCheck();
}
watch(loading, (value) => {
  if (value || updaterInitialized) return;
  updaterInitialized = true;
  void initUpdater();
});
onUnmounted(stopDailyCheck);

onMounted(async () => {
  // 用后端的编译期平台信息覆盖 userAgent 兜底值
  await initPlatform();
});

// 启动时主窗口是隐藏的（Rust 侧 tauri.conf.json 的 visible: false），首屏渲染完
// 再让后端显示：Windows 冷启动时 WebView2 初始化要几秒，先亮白窗口会被系统标成
// 「未响应」。等一帧，确保首屏已经画出来再显示，避免闪一下空白。
onMounted(async () => {
  await nextTick();
  try {
    await invoke("app_ready");
  } catch {
    // 浏览器里调试（没有 Tauri 命令）或命令失败时不阻塞界面
  }
});

// ========== Windows 自绘标题栏 ==========
const appWindow = getCurrentWindow();
const isMaximized = ref(false);
let resizeUnlisten: UnlistenFn | null = null;
// 标题栏按钮的 hover 是否允许生效。
// 收进托盘 / 最小化时窗口只是「隐藏」，WebView 里最后一次 hover 状态会留在
// 渲染树里，重新显示时关闭键会被画成红色（看起来像闪一下）。所以失焦就关掉
// hover，等窗口里真的来了鼠标移动再打开。
const titlebarHoverReady = ref(true);
let focusUnlisten: UnlistenFn | null = null;

function enableTitlebarHover() {
  titlebarHoverReady.value = true;
}

async function syncMaximized() {
  try {
    isMaximized.value = await appWindow.isMaximized();
  } catch {
    // 窗口 API 不可用时保留上一次状态，不打断界面
  }
}

function minimizeWindow() {
  void appWindow.minimize().catch((err) => {
    message.error(`最小化窗口失败: ${err}`);
  });
}

async function toggleMaximizeWindow() {
  try {
    await appWindow.toggleMaximize();
    await syncMaximized();
  } catch (err) {
    message.error(`切换窗口大小失败: ${err}`);
  }
}

function closeWindow() {
  void appWindow.close();
}

onMounted(async () => {
  await syncMaximized();
  try {
    resizeUnlisten = await appWindow.onResized(() => {
      void syncMaximized();
    });
  } catch {
    // 窗口事件不可用时不注册，按钮仍可正常切换
  }
  try {
    focusUnlisten = await appWindow.onFocusChanged(({ payload: focused }) => {
      if (!focused) {
        titlebarHoverReady.value = false;
      }
    });
  } catch {
    // 拿不到焦点事件时保持 hover 常开，只是可能残留在恢复显示时红一下
  }
  window.addEventListener("mousemove", enableTitlebarHover, { passive: true });
});
onUnmounted(() => {
  resizeUnlisten?.();
  resizeUnlisten = null;
  focusUnlisten?.();
  focusUnlisten = null;
  window.removeEventListener("mousemove", enableTitlebarHover);
});

const updateBusy = computed(
  () =>
    updateStatus.value === "checking" ||
    updateStatus.value === "downloading" ||
    updateStatus.value === "preparing" ||
    updateRestarting.value,
);

// 只有出现新版本时才在标题栏显示更新入口；平时这块留空；开发构建永不显示
const updateActionable = computed(
  () =>
    !devBuild.value &&
    (updateStatus.value === "available" ||
      updateStatus.value === "downloading" ||
      updateStatus.value === "ready" ||
      updateStatus.value === "preparing" ||
      updateStatus.value === "installed" ||
      // 下载/安装失败但版本信息还在时保留按钮，给一个「重试」入口
      (updateStatus.value === "error" && updateInfo.value !== null)),
);

const updateButtonLabel = computed(() => {
  if (updateStatus.value === "downloading") {
    const percent = Math.floor(updatePercentage.value);
    return percent > 0 ? `正在下载 ${percent}%` : "正在下载…";
  }
  if (updateStatus.value === "ready") return "重启更新";
  if (updateStatus.value === "preparing") return "安装中…";
  if (updateStatus.value === "installed") return updateRestarting.value ? "正在重启…" : "重启生效";
  if (updateStatus.value === "error") return "重试";
  return "更新";
});

const updateButtonTitle = computed(() => {
  if (updateStatus.value === "available" && updateInfo.value) {
    return `发现新版本 v${updateInfo.value.version}，正在后台下载`;
  }
  if (updateStatus.value === "downloading") {
    return "正在后台下载更新，下载完成后点「重启更新」即可安装";
  }
  if (updateStatus.value === "ready") return "更新包已下载，点击安装并重启";
  if (updateStatus.value === "installed") {
    return updateRestarting.value ? "正在重启应用以完成更新" : "重启应用以完成更新";
  }
  if (updateStatus.value === "preparing") return "正在断开 VPN 并准备安装";
  if (updateStatus.value === "error") return updateError.value;
  return "更新";
});

async function installPendingUpdate() {
  const ok = await installUpdate();
  if (!ok) {
    message.error(`更新失败: ${updateError.value}`);
  }
}

async function handleUpdateAction() {
  // 下载中 / 安装中按钮是禁用的，这里再挡一次，避免键盘等路径重复触发
  if (updateStatus.value === "downloading" || updateStatus.value === "preparing") return;
  if (updateStatus.value === "installed") {
    await restartApp();
    return;
  }
  const actionable =
    updateStatus.value === "ready" ||
    updateStatus.value === "available" ||
    (updateStatus.value === "error" && updateInfo.value !== null);
  if (!actionable) return;

  // 安装前会先断开 VPN：不先问一句，用户会觉得隧道莫名其妙掉了
  if (vpn.isConnected || vpn.phaseBusy || vpn.connecting) {
    Modal.confirm({
      title: "更新前先断开 VPN",
      content: vpn.isConnected
        ? "VPN 已连接。安装更新会先断开 VPN（还原路由和 DNS），然后退出并重启应用。"
        : "VPN 正在连接。安装更新会先取消这次连接，然后退出并重启应用。",
      okText: "继续更新",
      cancelText: "取消",
      onOk: () => installPendingUpdate(),
    });
    return;
  }
  await installPendingUpdate();
}

/** 设置页开关开发者模式：先落盘，再按新通道立刻检查一次 */
async function handleChangeDeveloperMode(enabled: boolean) {
  config.value.developer_mode = enabled;
  try {
    await saveConfig();
  } catch (err) {
    message.error(`保存开发者模式失败: ${err}`);
  }
  setDeveloperMode(enabled);
  if (!enabled && isPrerelease.value) {
    message.info(
      "当前已安装内测版；关闭开发者模式不会降级，下一个正式版发布后会自动回到稳定版",
    );
  }
  if (await isDevBuild()) return;
  await checkUpdate({ silent: true });
}

// 重命名分组（默认分组不允许重命名）
async function handleRenameGroup(id: string, name: string) {
  const group = config.value.groups.find((g) => g.id === id);
  if (!group) return;
  if (group.is_default) {
    message.warning(`默认分组「${group.name}」不可重命名`);
    return;
  }
  try {
    await renameGroup(id, name);
  } catch (err) {
    message.error(`重命名分组失败: ${err}`);
  }
}

// 笔记 / 附件（分组与项目共用，按当前选中实体落盘）
// 笔记带实体 id：切换实体时旧编辑器卸载补交，不能落到新选中项上
async function handleEntityNote(kind: EntityKind, id: string, note: string) {
  await updateNote(kind, id, note);
}

async function handleEntityAddAttachment(meta: AttachmentMeta) {
  const sel = selection.value;
  if (!sel) return;
  await addAttachment(sel.kind, sel.id, meta);
}

async function handleEntityRemoveAttachment(id: string) {
  const sel = selection.value;
  if (!sel) return;
  await removeAttachment(sel.kind, sel.id, id);
}

async function handleEntityRenameAttachment(id: string, name: string) {
  const sel = selection.value;
  if (!sel) return;
  await renameAttachment(sel.kind, sel.id, id, name);
}

async function handleUpdate(id: string, data: any) {
  await updateProject(id, data);
}

async function handleSetDefaultUploadDir(dir: string | null) {
  try {
    await setDefaultUploadDir(dir);
    message.success(
      dir ? `全局默认上传目录已设为: ${dir}` : "已清除全局默认上传目录",
    );
  } catch (err) {
    message.error(`设置全局默认上传目录失败: ${err}`);
  }
}

async function handlePack(project: ProjectConfig, asZip: boolean = false) {
  // 项目自己的排除规则优先；没配置（null / 空）时沿用全局默认，避免把空数组
  // 传给后端（后端把空规则当成「不排除」，会把 .git、node_modules 一起打进去）。
  const exclude = project.pack_exclude?.length
    ? project.pack_exclude
    : config.value.default_exclude;
  await pack(project, exclude, asZip);

  // 钉钉通知失败不影响打包结果（包已经打好），但要把原因显示出来，不能静默
  const notify = packResult.value?.notify;
  if (notify && !notify.ok) {
    message.error(`钉钉通知：${notify.message}`);
  }

  // 打包成功且有产物时，按项目开关在 Finder / 资源管理器里显示并选中；
  // 打开失败只提示，不把已经成功的打包改成失败。
  if (!(project.pack_reveal_output ?? true)) return;
  const result = packResult.value;
  if (!result?.success || !result.output_path || result.copied_files === 0) return;
  try {
    await revealPath(result.output_path);
  } catch (err) {
    message.error(`打开打包目录失败: ${err}`);
  }
}
</script>

<template>
  <ConfigProvider :locale="zhCN" :theme="antdTheme">
  <div class="app-layout" :style="{ '--pane-left-width': `${paneWidth}px` }">
    <!-- 标题栏：整条可拖动窗口；macOS 下红绿灯浮在左侧，留白由 CSS 处理 -->
    <header
      class="titlebar"
      :class="{ 'titlebar-mac': isMac, 'titlebar-windows': isWindows }"
      :data-tauri-drag-region="isMac ? 'deep' : undefined"
    >
      <!-- Windows 去掉原生标题栏后，用一层透明区域负责拖动；按钮在上层不触发拖动 -->
      <!-- 空白处交给 Tauri 的 drag region：单击拖动、双击最大化都由原生处理 -->
      <div
        v-if="isWindows"
        class="titlebar-drag-layer"
        data-tauri-drag-region
      ></div>
      <!-- macOS 有原生红绿灯、应用名也在菜单栏里，标题栏不再重复品牌；
           Windows 自绘标题栏需要品牌标识，保持原样 -->
      <div v-if="!isMac" class="titlebar-brand">
        <img class="app-icon" :src="appIcon" alt="" draggable="false" />
        <span class="app-name">{{ appName }}</span>
      </div>
      <!-- 居中搜索：仿 VS Code 命令中心，点击或 ⌘/Ctrl+P 呼出快速搜索 -->
      <button
        class="titlebar-search"
        :title="shortcutTitle('搜索附件或项目', 'P')"
        aria-label="搜索附件或项目"
        @click="openQuickSearch"
      >
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
          <circle cx="11" cy="11" r="6" />
          <path d="M15.5 15.5L20 20" />
        </svg>
        <span class="titlebar-search-label">搜索附件或项目</span>
        <span class="titlebar-search-hint">{{ isMac ? '⌘P' : 'Ctrl+P' }}</span>
      </button>
      <div class="titlebar-actions">
        <button
          v-if="updateActionable"
          class="update-btn update-btn-titlebar update-btn-primary"
          :disabled="updateBusy"
          :title="updateButtonTitle"
          :aria-label="updateButtonTitle"
          @click="handleUpdateAction"
        >
          {{ updateButtonLabel }}
        </button>
        <span
          v-if="isPrerelease && updateActionable"
          class="titlebar-dev-tag titlebar-beta-tag"
          :title="betaTagTitle"
          >{{ betaTagLabel }}</span
        >
        <span v-if="devBuild" class="titlebar-dev-tag" title="开发构建">dev</span>
      </div>
      <div
        v-if="isWindows"
        class="window-controls"
        :class="{ 'hover-ready': titlebarHoverReady }"
        aria-label="窗口控制"
      >
        <button
          class="window-control"
          type="button"
          title="最小化"
          aria-label="最小化"
          @click="minimizeWindow"
        >
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d="M2 6h8" />
          </svg>
        </button>
        <button
          class="window-control"
          type="button"
          :title="isMaximized ? '还原' : '最大化'"
          :aria-label="isMaximized ? '还原' : '最大化'"
          @click="toggleMaximizeWindow"
        >
          <svg v-if="isMaximized" viewBox="0 0 12 12" aria-hidden="true">
            <rect x="2.2" y="3.2" width="6" height="6" rx="0.6" />
            <path d="M4.2 3.2V2.1h5.7v5.7H8.8" />
          </svg>
          <svg v-else viewBox="0 0 12 12" aria-hidden="true">
            <rect x="2" y="2" width="8" height="8" rx="0.6" />
          </svg>
        </button>
        <button
          class="window-control window-control-close"
          type="button"
          title="关闭"
          aria-label="关闭"
          @click="closeWindow"
        >
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" />
          </svg>
        </button>
      </div>
    </header>

    <div class="workbench">
      <!-- 工具图标栏 -->
      <nav class="rail" :class="{ 'rail-solo': railSolo }" aria-label="工具">
        <div class="rail-group">
          <button
            class="rail-btn"
            :class="{ active: view === 'home' }"
            :aria-current="view === 'home' ? 'page' : undefined"
            :aria-label="
              view === 'home'
                ? treeCollapsed
                  ? '展开项目树'
                  : '折叠项目树'
                : '项目'
            "
            @click="selectTool('home')"
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M3 7a2 2 0 0 1 2-2h4.2a2 2 0 0 1 1.6.8L12 7h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
            </svg>
          </button>
          <button
            class="rail-btn"
            :class="{ active: view === 'proxy', 'vpn-connected': vpn.isConnected }"
            :aria-current="view === 'proxy' ? 'page' : undefined"
            :aria-expanded="view === 'proxy' ? !vpnMenuCollapsed : undefined"
            aria-controls="vpn-profile-menu"
            :aria-label="
              view === 'proxy'
                ? vpnMenuCollapsed
                  ? '展开 VPN 配置'
                  : '收起 VPN 配置'
                : '代理'
            "
            @click="selectTool('proxy')"
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M12 3l7 3v5.2c0 4.5-3 7.9-7 9.8-4-1.9-7-5.3-7-9.8V6z" />
              <path d="M9.5 12.2l1.8 1.9 3.4-3.7" />
            </svg>
            <span class="rail-vpn-badge">
              <VpnStatusDot :state="vpnDotState" size="md" glow />
            </span>
          </button>
          <!-- LANLink：发现同一局域网里运行本应用的设备并互传文件 -->
          <button
            class="rail-btn"
            :class="{ active: view === 'lanshare' }"
            :aria-current="view === 'lanshare' ? 'page' : undefined"
            :aria-expanded="view === 'lanshare' ? !lanMenuCollapsed : undefined"
            aria-label="LANLink"
            @click="selectTool('lanshare')"
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <circle cx="6" cy="12" r="2.3" />
              <circle cx="18" cy="6" r="2.3" />
              <circle cx="18" cy="18" r="2.3" />
              <path d="M8.1 10.9l7.8-3.8M8.1 13.1l7.8 3.8" />
            </svg>
            <!-- 有未读消息时右上角红点（不挡点击，纯展示） -->
            <span v-if="lanUnread > 0" class="rail-unread-dot" aria-hidden="true"></span>
          </button>
          <!-- 清理工具：系统清理（软件卸载 + 内存占用） -->
          <button
            class="rail-btn"
            :class="{ active: view === 'cleaner' }"
            :aria-current="view === 'cleaner' ? 'page' : undefined"
            :aria-expanded="view === 'cleaner' ? !cleanerMenuCollapsed : undefined"
            aria-label="系统"
            @click="selectTool('cleaner')"
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M12 3.5l1.8 4.4 4.4 1.8-4.4 1.8L12 15.9l-1.8-4.4L5.8 9.7l4.4-1.8z" />
              <path d="M18.5 15l.8 1.9 1.9.8-1.9.8-.8 1.9-.8-1.9-1.9-.8 1.9-.8z" />
            </svg>
          </button>
        </div>
        <div class="rail-bottom">
          <button
            class="rail-btn"
            :class="{ active: view === 'settings' }"
            :aria-current="view === 'settings' ? 'page' : undefined"
            :aria-expanded="view === 'settings' ? !settingsMenuCollapsed : undefined"
            aria-label="设置"
            @click="selectTool('settings')"
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
              <circle cx="12" cy="12" r="3" />
            </svg>
          </button>
        </div>
      </nav>

      <!-- 项目树面板：可拖拽宽度、可折叠 -->
      <aside
        v-show="view === 'home' && !treeCollapsed"
        class="tree-panel"
        :style="{ width: paneWidth + 'px' }"
      >
        <ProjectList
          :groups="config.groups"
          :projects="config.projects ?? []"
          :tree-order="config.tree_order ?? []"
          :selected-id="selectedId"
          @select="handleSelect"
          @create="openCreateModal('group')"
          @delete-group="requestDeleteGroup"
          @rename-group="handleRenameGroup"
          @add-project="openAddForm"
          @delete-project="requestDeleteProject"
          @reorder-root="reorderRoot"
          @reorder-projects="reorderProjects"
          @move-project="moveProject"
        />
      </aside>
      <PaneResizer
        v-show="view === 'home' && !treeCollapsed"
        class="resizer-tree"
        label="调整项目树宽度"
      />

      <!-- 工作区：按工具切换内容 -->
      <main class="workspace" :class="{ 'tree-collapsed': treeCollapsed }">
        <!-- 更新重启后的一次性「本次更新」页：左侧不选中、树收起 -->
        <div v-show="view === 'whats-new'" class="workspace-body whats-new-body">
          <WhatsNewPanel
            v-if="whatsNew"
            :version="whatsNew.version"
            :notes="whatsNew.notes"
            :date="whatsNew.date"
            @close="closeWhatsNew"
          />
        </div>

        <!-- 项目工具 -->
        <div v-show="view === 'home'" class="workspace-body home-body">
          <div class="config-section">
            <GroupDetail
              v-if="selection && selection.kind === 'group' && selectedGroup"
              :key="'group-' + selection.id"
              :group="selectedGroup"
              :default-upload-dir="config.default_upload_dir"
              @update-note="(id, note) => handleEntityNote('group', id, note)"
              @open-settings="handleOpenSettings"
              @add-attachment="handleEntityAddAttachment"
              @remove-attachment="handleEntityRemoveAttachment"
              @rename-attachment="handleEntityRenameAttachment"
            />
            <ProjectDetail
              v-else-if="selection && selection.kind === 'project' && selectedProject"
              :key="'project-' + selection.id"
              :project="selectedProject"
              :default-upload-dir="config.default_upload_dir"
              :default-exclude="config.default_exclude"
              @update="handleUpdate"
              @pack="handlePack"
              @update-note="(id, note) => handleEntityNote('project', id, note)"
              @open-settings="handleOpenSettings"
              @add-attachment="handleEntityAddAttachment"
              @remove-attachment="handleEntityRemoveAttachment"
              @rename-attachment="handleEntityRenameAttachment"
            />
            <div v-else class="no-selection">
              <p>请选择左侧的分组或项目</p>
            </div>
          </div>

          <PackProgress :progress="progress" :packing="packing" :result="packResult" :error="packError" />
        </div>

        <!-- 代理工具 -->
        <div v-show="view === 'proxy'" class="workspace-body proxy-body">
          <VpnPanel
            :vpn="vpn"
            :active="view === 'proxy'"
            :menu-collapsed="vpnMenuCollapsed"
          />
        </div>

        <!-- 清理工具 -->
        <div v-show="view === 'cleaner'" class="workspace-body">
          <CleanerPanel :active="view === 'cleaner'" :menu-collapsed="cleanerMenuCollapsed" />
        </div>

        <!-- LANLink 工具 -->
        <div v-show="view === 'lanshare'" class="workspace-body">
          <LanSharePanel :active="view === 'lanshare'" :menu-collapsed="lanMenuCollapsed" />
        </div>

        <!-- 设置工具 -->
        <div v-show="view === 'settings'" class="workspace-body">
          <SettingsPanel
            :active="view === 'settings'"
            :default-upload-dir="config.default_upload_dir"
            :menu-collapsed="settingsMenuCollapsed"
            :oa-vpn-configured="oaVpnConfigured"
            :developer-mode="developerMode"
            @update-default-upload-dir="handleSetDefaultUploadDir"
            @change-developer-mode="handleChangeDeveloperMode"
          />
        </div>

      </main>
    </div>

      <!-- 新建弹窗：顶部选新建分组 / 新建项目，下面切换对应表单 -->
      <Modal
        v-model:open="showCreateModal"
        :title="createTabsVisible ? '新建' : '添加项目'"
        :width="560"
        ok-text="创建"
        cancel-text="取消"
        :mask-closable="false"
        @ok="submitCreate"
      >
        <Segmented
          v-if="createTabsVisible"
          :value="createTab"
          :options="createTabOptions"
          block
          class="create-tabs"
          @change="(value) => switchCreateTab(value as CreateTab)"
        />

        <Form
          v-if="createTabsVisible && createTab === 'group'"
          ref="groupFormRef"
          :model="groupFormModel"
          :validate-trigger="[]"
          layout="vertical"
          @submit.prevent
        >
          <FormItem
            label="分组名称"
            name="name"
            :rules="[
              {
                required: true,
                whitespace: true,
                message: '请填写分组名称',
                trigger: [],
              },
            ]"
          >
            <Input
              ref="groupNameInputEl"
              v-model:value="newGroupName"
              placeholder="请输入分组名称"
              @keydown.enter.prevent="submitCreate"
            />
          </FormItem>
        </Form>

        <Form
          v-else
          ref="projectFormRef"
          :model="projectFormModel"
          :validate-trigger="[]"
          layout="vertical"
          @submit.prevent
        >
          <FormItem
            label="项目名称"
            name="name"
            :rules="[
              {
                required: true,
                whitespace: true,
                message: '请填写项目名称',
                trigger: [],
              },
            ]"
          >
            <Input
              ref="projectNameInputEl"
              v-model:value="newProjectName"
              placeholder="项目名称"
              @keydown.enter.prevent="submitCreate"
            />
          </FormItem>
          <FormItem
            label="项目目录"
            name="source"
            :rules="[
              { required: true, message: '请选择项目目录', trigger: [] },
            ]"
          >
            <div class="dir-row">
              <Input
                :value="newProjectSource"
                :title="newProjectSource"
                placeholder="选择项目目录"
                readonly
              />
              <Button @click="selectNewSource">选择</Button>
            </div>
          </FormItem>
          <FormItem label="输出目录（可选，默认为项目目录-dist）">
            <div class="dir-row">
              <Input
                v-model:value="newProjectOutput"
                placeholder="选择输出目录"
                @keydown.enter.prevent="submitCreate"
              />
              <Button @click="selectNewOutput">选择</Button>
            </div>
          </FormItem>
        </Form>
      </Modal>

      <!-- 删除确认弹窗：单次确认 + 默认不勾选的「同时删除附件文件」 -->
      <Modal
        v-model:open="deleteModalOpen"
        title="删除确认"
        ok-text="确认删除"
        cancel-text="取消"
        ok-type="danger"
        :mask-closable="false"
        @ok="confirmDelete"
      >
        <p class="delete-modal-text">
          确认删除{{ deleteTarget?.kind === "group" ? "分组" : "项目" }}「{{
            deleteTarget?.name
          }}」{{ deleteTarget?.suffix }}？此操作不可恢复。
        </p>
        <Checkbox v-model:checked="deleteWithFiles">同时删除附件文件</Checkbox>
      </Modal>

      <!-- VS Code 式快速搜索：⌘/Ctrl+P 或标题栏搜索按钮呼出 -->
      <QuickOpenPalette
        v-if="quickOpenVisible"
        :items="quickItems"
        :projects="quickProjects"
        @close="quickOpenVisible = false"
        @choose="handleQuickChoose"
      />

      <!-- 快速搜索选中的附件：应用内预览，不再解密到临时文件 -->
      <AttachmentPreview v-model:open="quickPreviewOpen" :meta="quickPreviewMeta" />
  </div>
  </ConfigProvider>
</template>

<style scoped>
.app-layout {
  display: flex;
  flex-direction: column;
  height: 100vh;
  background: var(--bg-secondary);
}

/* 标题栏：承载窗口拖动、当前工具、版本与更新按钮 */
.titlebar {
  position: relative;
  flex-shrink: 0;
  height: 38px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 0 12px 0 16px;
  background: transparent;
}
.titlebar-mac {
  padding-left: 80px;
}
.titlebar-windows {
  padding-right: 0;
}
/* 透明拖动层在内容下面；品牌、搜索、更新按钮和窗口按钮都在上层 */
.titlebar-drag-layer {
  position: absolute;
  inset: 0;
  z-index: 0;
}
.titlebar > * {
  z-index: 1;
}
.titlebar > .titlebar-drag-layer {
  z-index: 0;
}
.titlebar-brand {
  display: flex;
  align-items: center;
  min-width: 0;
  z-index: 2;
  /* 品牌区域只做展示，鼠标事件交给下面的拖动层 */
  pointer-events: none;
  user-select: none;
}
.app-icon {
  width: 16px;
  height: 16px;
  margin-right: 8px;
  object-fit: contain;
  flex-shrink: 0;
}
.app-name {
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
  white-space: nowrap;
}
.titlebar-actions {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-shrink: 0;
  /* 窗口按钮是第三个 flex 子项，必须把 actions 推到右侧，否则 space-between
     会把它放在标题栏正中 */
  margin-left: auto;
  z-index: 2;
}
.titlebar-windows .titlebar-actions {
  margin-right: 8px;
}
.window-controls {
  display: flex;
  align-self: stretch;
  flex-shrink: 0;
  z-index: 2;
}
.window-control {
  width: 46px;
  height: 100%;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  border-radius: 0;
  background: transparent;
  color: var(--text-secondary);
  cursor: default;
}
.window-controls.hover-ready .window-control:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}
.window-control:focus-visible {
  outline: 1px solid var(--primary);
  outline-offset: -2px;
}
.window-control svg {
  width: 12px;
  height: 12px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1;
}
.window-controls.hover-ready .window-control-close:hover {
  background: var(--danger);
  color: var(--on-primary);
}
.titlebar-search {
  position: absolute;
  left: 50%;
  top: 50%;
  transform: translate(-50%, -50%);
  z-index: 2;
  display: flex;
  align-items: center;
  gap: 8px;
  width: min(440px, 38vw);
  height: 24px;
  padding: 0 12px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-primary);
  color: var(--text-muted);
  cursor: pointer;
}
.titlebar-search:hover {
  border-color: var(--primary);
  color: var(--text-secondary);
}
.titlebar-search svg {
  width: 14px;
  height: 14px;
  flex-shrink: 0;
}
.titlebar-search-label {
  font-size: 12px;
}
.titlebar-search-hint {
  margin-left: auto;
  font-size: 12px;
  color: var(--text-muted);
}

/* 图标栏 + 项目树 + 工作区 */
.workbench {
  flex: 1;
  min-height: 0;
  display: flex;
  overflow: hidden;
}
.rail {
  width: 56px;
  flex-shrink: 0;
  margin: 0 0 8px 4px;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  padding: 8px 0;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-lg) 0 0 var(--radius-lg);
  background: var(--bg-primary);
}
/* 左边没有模块栏时（清理 / 设置 / 收起模块栏），rail 自己就是一张完整卡片 */
.rail.rail-solo {
  border-radius: var(--radius-lg);
}
.rail-group,
.rail-bottom {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 4px;
}
.rail-btn {
  position: relative;
  width: 40px;
  height: 40px;
  display: flex;
  align-items: center;
  justify-content: center;
  border: none;
  border-radius: var(--radius-md);
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
  transition: background 0.15s, color 0.15s;
}
.rail-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}
.rail-btn.active {
  background: rgba(59, 130, 246, 0.1);
  color: var(--primary);
}
.rail-btn.active::before {
  content: "";
  position: absolute;
  left: -8px;
  top: 8px;
  bottom: 8px;
  width: 4px;
  border-radius: 0 2px 2px 0;
  background: var(--primary);
}
.rail-btn.vpn-connected,
.rail-btn.vpn-connected:hover {
  color: var(--success);
}
.rail-btn.vpn-connected.active {
  background: rgba(16, 185, 129, 0.1);
}
.rail-btn.vpn-connected.active::before {
  background: var(--success);
}
.rail-btn:focus-visible {
  outline: 2px solid var(--primary);
  outline-offset: 2px;
}
.rail-btn svg {
  width: 20px;
  height: 20px;
}
/* LANLink 未读红点：8px + 白描边，active（淡蓝底）和普通白底上都看得清；不接管点击 */
.rail-unread-dot {
  position: absolute;
  top: 6px;
  right: 6px;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--danger);
  box-shadow: 0 0 0 2px var(--bg-primary);
  pointer-events: none;
}

.rail-vpn-badge {
  position: absolute;
  right: 4px;
  bottom: 4px;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: var(--bg-primary);
  line-height: 0;
}

/* 项目树面板 */
/* 项目树：和 rail 拼成左栏卡片——顶/右/下 1px 线，下留 8px，圆角只做右侧两只角 */
.tree-panel {
  position: relative;
  flex-shrink: 0;
  min-width: 0;
  display: flex;
  flex-direction: column;
  margin-bottom: 8px;
  border: 1px solid var(--border-color);
  border-left: 0;
  border-radius: 0 var(--radius-lg) var(--radius-lg) 0;
  background: var(--bg-primary);
  overflow: hidden;
}
/* 工作区 */
.workspace {
  position: relative;
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.workspace-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
/* 项目详情：右栏是一张独立卡片，顶部贴住标题栏，右留 4px、下留 8px，整圈 1px 边框 + 12px 圆角 */
.home-body {
  overflow: hidden;
  margin: 0 4px 8px 0;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: var(--radius-lg);
}
/* 本次更新：左侧只有 rail，卡片自己补 4px 间隙 */
.whats-new-body {
  margin: 0 4px 8px;
  background: var(--bg-primary);
  border: 1px solid var(--border-color);
  border-radius: var(--radius-lg);
}
/* 项目树收起后左侧没有栏了，卡片自己补上和 rail 之间的 4px 间隙 */
.workspace.tree-collapsed .home-body {
  margin-left: 4px;
}

/* 窄窗口：先收起项目树；卡片自己补左边距，四周间距保持不变 */
@media (max-width: 900px) {
  .tree-panel,
  .resizer-tree {
    display: none !important;
  }
  .home-body {
    margin-left: 4px;
  }
}
/* 软件更新按钮（标题栏内） */
.update-btn {
  padding: 4px 12px;
  border: 1px solid var(--border-color);
  border-radius: var(--radius-md);
  background: var(--bg-input);
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
  transition: background-color 0.2s ease, color 0.2s ease, border-color 0.2s ease;
  white-space: nowrap;
}
.update-btn:hover:not(:disabled) {
  border-color: var(--primary);
  color: var(--primary);
}
.update-btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}
/* 有更新时用「打包」同一套主色实心样式，避免标题栏里冒出第二个强调色 */
.update-btn-primary {
  border-color: var(--primary);
  background: var(--primary);
  color: var(--on-primary);
  font-weight: 500;
}
.update-btn-primary:hover:not(:disabled) {
  border-color: var(--primary-hover);
  background: var(--primary-hover);
  color: var(--on-primary);
}
.update-btn-titlebar {
  width: auto;
}

/* 开发版标识：标题栏「更新」按钮后面那个 dev 小标签（发布版不渲染） */
.titlebar-dev-tag {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  height: 18px;
  padding: 0 8px;
  border-radius: var(--radius-md);
  background: var(--bg-tag);
  color: var(--text-tag);
  font-size: 12px;
  font-weight: 600;
  letter-spacing: 0.02em;
  user-select: none;
}
/* 内测版标识：和 dev 标签同形，换成主色实心 */
.titlebar-beta-tag {
  background: var(--primary);
  color: var(--on-primary);
}

.config-section {
  flex: 1;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

/* 添加项目弹窗里的目录选择行 */
.create-tabs {
  margin-bottom: 16px;
}
.dir-row {
  display: flex;
  gap: 8px;
}
.dir-row .ant-input,
.dir-row .ant-input-affix-wrapper {
  flex: 1;
  min-width: 0;
}

/* 删除确认弹窗正文 */
.delete-modal-text {
  font-size: 14px;
  color: var(--text-secondary);
  line-height: 1.6;
  margin-bottom: 12px;
}

/* 未选中任何分组/项目时的占位 */
.no-selection {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  color: var(--text-muted);
  font-size: 14px;
}
</style>
