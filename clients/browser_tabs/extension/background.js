// `tabs` API はタイトル・URLを読み、指定タブを前面化するためだけに使う。
// 取得した一覧は Native Messaging host 経由でローカルの waypoint だけへ送る。

// Edge のお気に入り編集 (FR-6.17) は別ファイル。タブ連携とは独立した host に接続する。
importScripts("bookmarks.js");

const HOST_NAME = "com.ntaksh42.waypoint.tabs";
const browser = navigator.userAgent.includes("Edg/") ? "edge" : "chrome";
let port;
let snapshotTimer;
let retryTimer;
let connectTimer;
let retryDelayMs = 1000;

function clearRetry() {
  clearTimeout(retryTimer);
  retryTimer = undefined;
}

function scheduleRetry() {
  clearRetry();
  const delay = retryDelayMs;
  retryDelayMs = Math.min(retryDelayMs * 2, 10000);
  retryTimer = setTimeout(() => {
    retryTimer = undefined;
    sendSnapshot();
  }, delay);
}

function scheduleSnapshot() {
  clearRetry();
  clearTimeout(snapshotTimer);
  snapshotTimer = setTimeout(sendSnapshot, 120);
}

async function sendSnapshot() {
  const connection = port;
  if (!connection) return;
  const tabs = await chrome.tabs.query({});
  if (port !== connection) return;
  connection.postMessage({
    type: "tabs",
    browser,
    tabs: tabs
      .filter((tab) => Number.isInteger(tab.id) && Number.isInteger(tab.windowId))
      .map((tab) => ({
        id: tab.id,
        windowId: tab.windowId,
        title: tab.title || "",
        url: tab.url || tab.pendingUrl || "",
      })),
  });
}

async function focusTab(message) {
  if (message.browser !== browser) return;
  try {
    const tab = await chrome.tabs.get(message.tabId);
    // 接続を指定した別名はタブ ID で特定し、移動直後も今のウィンドウを使う。
    if (message.focusOnly !== true && tab.windowId !== message.windowId) return;
    await chrome.windows.update(tab.windowId, { focused: true });
    await chrome.tabs.update(message.tabId, { active: true });
  } catch {
    // タブが閉じた直後の要求は無視し、最新スナップショットで常駐側を追随させる。
    scheduleSnapshot();
  }
}

function scheduleConnect() {
  clearTimeout(connectTimer);
  connectTimer = setTimeout(() => {
    connectTimer = undefined;
    connect();
  }, 1000);
}

function connect() {
  clearRetry();
  clearTimeout(connectTimer);
  connectTimer = undefined;
  retryDelayMs = 1000;
  try {
    port = chrome.runtime.connectNative(HOST_NAME);
  } catch {
    port = undefined;
    scheduleConnect();
    return;
  }
  port.onMessage.addListener((message) => {
    if (message.type === "focus") focusTab(message);
    if (message.type === "resend") scheduleSnapshot();
    if (message.type === "ack") {
      if (message.connected) {
        clearRetry();
        retryDelayMs = 1000;
      } else if (message.error === "snapshot_too_large") {
        // 同じ過大スナップショットを送り直さない (次のタブ変更まで待つ)
        clearRetry();
        retryDelayMs = 1000;
      } else {
        scheduleRetry();
      }
    }
  });
  port.onDisconnect.addListener(() => {
    port = undefined;
    clearRetry();
    retryDelayMs = 1000;
    scheduleConnect();
  });
  scheduleSnapshot();
}

chrome.tabs.onCreated.addListener(scheduleSnapshot);
chrome.tabs.onRemoved.addListener(scheduleSnapshot);
// 読み込み状態・favicon・音声などでも発火するので、一覧に出る項目
// (URL・タイトル) が変わったときと読み込み完了だけ送る
chrome.tabs.onUpdated.addListener((_tabId, changeInfo) => {
  if (changeInfo.url || changeInfo.title || changeInfo.status === "complete") {
    scheduleSnapshot();
  }
});
// アドレスバーで確定したページを先読み済みのものに差し替えると、タブ ID が
// 変わるのに onCreated / onUpdated は来ない
chrome.tabs.onReplaced.addListener(scheduleSnapshot);
chrome.tabs.onMoved.addListener(scheduleSnapshot);
chrome.tabs.onAttached.addListener(scheduleSnapshot);
chrome.tabs.onDetached.addListener(scheduleSnapshot);
chrome.tabs.onActivated.addListener(scheduleSnapshot);
chrome.windows.onRemoved.addListener(scheduleSnapshot);

connect();
