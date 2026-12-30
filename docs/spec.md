# waypoint 仕様書

- 版: `Cargo.toml` の `version`
- 対象: Windows 10 22H2 以降

Windows の常駐型ランチャー。ホットキーで Quick Launch を開き、フォルダ・ウィンドウ・アプリ・ブックマークなどを検索して開く。

Azure DevOps 検索 (`az `) は [spec-azure.md](spec-azure.md) にある。

要件番号は `FR-<章>.<項>` の形で、コードのコメントから参照する。1・2 章 (中ボタンのトリガーとフォルダメニュー) は廃止したため欠番にしている。消した要件の番号は再利用しない。

---

## 用語

| 用語 | 意味 |
|---|---|
| 項目 | 設定ファイルに登録したフォルダ・ファイルなど |
| 元ウィンドウ | Quick Launch を開く直前に最前面だったウィンドウ |
| 常駐部 | トレイに常駐する本体プロセス (`waypoint.exe`) |
| 管理画面 | 設定を編集する別プロセス (`waypoint-settings.exe`) |

---

## 3. 項目の型

| 型 | 選んだときの動作 |
|---|---|
| `folder` | フォルダを開く |
| `file` | 関連付けアプリで開く |
| `specialFolder` | 既知フォルダ (Downloads など) を開く |
| `shell` | シェル名前空間 (PC・ネットワーク・コントロールパネル・ごみ箱など) を開く |
| `submenu` | 子項目をまとめる。子の候補名にグループ名が付く |
| `separator` | 検索対象にしない |

## 4. フォルダの開き方

- 4.1: `newWindow` (既定): 新しいウィンドウで開く
- 4.2: `reuse`: 元ウィンドウ (エクスプローラー) の表示先を変える。元ウィンドウがエクスプローラーでなければ `newWindow`
- 4.3: `Shift+Enter` は常に `newWindow`、`Ctrl+Enter` は常に `reuse`
- 4.4: 開いたウィンドウはトリガーのあったモニターに置く

## 5. 変数

- 5.1: `%NAME%`: 環境変数
- 5.2: `{NAME}`: 設定ファイルのユーザー変数。パスに含まれる文字としての `{` は `{}` と書く
- 5.4: 解決できない変数を含む項目は候補に出さず、ログに記録する

## 6. 管理画面

トレイのメニューか Quick Launch の `Settings` (9.20) から開く。タブは Favorites・Quick Launch・Variables・Azure DevOps の 4 つ。この章には画面での操作を書き、値の意味と既定値は各項から参照する章に書く。

### 共通

- Save で全タブの変更をまとめて保存し、常駐部へ反映する。Save & Close は保存できたときだけ閉じる
- 変更があると上端に `Unsaved changes` を出す。未保存で閉じると、保存する・しない・戻るを選べる
- 画面を開いた後に `config.json` か `shared.json` が外部で変更されていたら、上書きするかを保存前に確認する
- ホットキーとエディターのコマンドが空、表示件数が範囲外、変数名が空か重複のときは、理由を出して保存しない
- 設定ファイルを読めないときは、エラーを出して閉じる。ファイルは変更しない
- 画面に無い設定項目は、保存しても元の値を保つ。廃止した `trigger` と `menu` は取り除く
- PAT は設定ファイルに書かず、資格情報マネージャーへ保存する。入力したまま Save したときも保存する

### Favorites タブ

- 左に候補グループのツリー、右に選んだグループの項目の一覧
- 項目の追加・編集・削除・複製・コピー＆ペースト。編集できるのは型 (3 章) ごとの項目で、`icon` は設定ファイルで指定する
- Special folders: デスクトップやごみ箱などをまとめたグループを追加する
- 並べ替え: 上下ボタン、ドラッグ (1 件ずつ)
- パス指定: ダイアログ、エクスプローラーからのドロップ
- 複数選択: `Ctrl+クリック` / `Shift+クリック` / `Shift+矢印` / `Ctrl+A`。削除・移動・複製と上下ボタンはまとめて適用する
- 複数選択で Edit: 開き方とブランチ表示をまとめて変える
- Move...: 選んだ項目を別グループの末尾へ移す
- 検索 (`Ctrl+F`): 全グループから名前・パスで探す。結果を選んで Edit を押すかダブルクリックすると、その項目へ移る。検索中は項目を変更できない
- ツリーと Move... の移動先は名前で絞り込める
- フォルダの一括取り込み (Import...): 起点と深さ (0〜10) を指定し、サブフォルダをグループとして登録する。取り込み前に名前の変更と除外ができる。取り込み後は元フォルダと同期しない
- 登録済みフォルダの右クリックメニューの Import subfolders... は、そのフォルダをグループに変え、元のフォルダとサブフォルダを中に入れる
- Automatically remove folders and files that no longer exist: 存在しないパスの自動削除 (7.8) を切り替える

| キー | 動作 |
|---|---|
| `Ctrl+F` | 検索欄へ移る。他のタブからも使える |
| `Esc` | 検索をやめる |
| `Ctrl+A` | すべて選ぶ |
| `Ctrl+C` / `Ctrl+V` | コピー / 開いているグループの末尾へペースト |
| `Ctrl+D` | 複製 |
| `Alt+Up` / `Alt+Down` | 上へ / 下へ動かす |
| `Delete` | 削除 (確認あり) |

`Ctrl+F` 以外は Favorites タブだけで働く。テキスト欄に入力しているときは、`Esc` だけが働く。

### Quick Launch タブ

| 画面の項目 | 設定 (`settings.quickLaunch`) |
|---|---|
| Quick Launch hotkey | `hotkey` (6.8) |
| Search sources | `include...` の各項目と `searchPaths` |
| Web search engine | `webSearchEngine` |
| Editor command | `editorCommand` |
| Visible results | `visibleResults` |
| Show on monitor | `monitor` |
| Empty list sections | `listSections` (9.1.1) |
| Default search ranking | `searchRanking` と `searchSourceOrder` (9.5.3) |

- 値の意味と既定値は「設定ファイルの形式」の表にある
- 6.8 / 6.8.1: ホットキー: 文字で入力するか、Record を押してから実際に押して記録する (`Win+W` など予約済みのキーも可)。記録できるのは A〜Z・0〜9・F1〜F24・Space と修飾キーの組み合わせで、`Esc` で取り消す

### Variables タブ

- ユーザー変数 (5.2) の追加・編集・削除。名前と値はセルで直接編集する
- パスには `{NAME}` の形で書く

### Azure DevOps タブ

- Enable Azure DevOps search で `az ` 検索の有効・無効を切り替える
- Connection: 組織と PAT を入力し、プロジェクトの一覧を取得して監視するものを選ぶ。PAT の保存と削除は、画面の Save を待たずに反映する
- Watched projects: 組織ごとのツリーで、追加・削除・絞り込みができる。組織には PAT の有無、プロジェクトには優先度と同期する対象を示す。同じ組織の中ではドラッグで優先度を変えられる
- Project details: 組織、プロジェクト、別名、優先度、同期する対象 (PR / Pipeline / Work Item)、リポジトリ、Area Path、Iteration Path を編集する。リポジトリと Area Path は一覧から選ぶ
- Suggest priorities from recent activity: 自分の直近 90 日の Work Item が多い順に優先度を振り直す
- Import / Export: 監視するプロジェクトの一覧を JSON で読み書きする。Import は今の一覧を置き換え、形式が合わないファイルは取り込まない
- 認証と各項目の意味は [spec-azure.md](spec-azure.md) にある

### Edge お気に入りの編集 (6.16〜6.20)

- `waypoint-settings.exe --bookmarks` で開く。同時に 1 つまで
- 左にフォルダツリー (件数付き)、右に一覧。名前と URL はセルで直接編集できる
- 一括操作: 移動・置換 (正規表現可、プレビュー付き)・削除・並べ替え・名前順・重複 URL の削除
- フォルダの作成・名前変更・削除はツリーで行う。最上位フォルダは変えられない
- 絞り込み: 空白区切りの語 (AND) を名前・URL・フォルダに部分一致。重複だけの表示、配下を含めるかを切り替えられる
- `Ctrl+Z` で 30 件まで戻せる。Redo は無い
- 起動時と一括操作の前に `%LOCALAPPDATA%\waypoint\bookmark-backups\` へバックアップする (新しい 30 件を残す)
- 読み書きはブラウザ拡張 (Waypoint Tab Bridge) 経由。Chrome は対象外

## 7. 設定ファイル

- 7.1: 場所: `%APPDATA%\waypoint\config.json`
- 7.2: 無ければ既定値で作る
- 7.3: 保存は一時ファイルへ書いてから置き換える。項目の順序を保つ
- 7.4: 読めない JSON のときは候補なしで起動し、トレイ通知で知らせる。ファイルは上書きしない
- 7.5: 利用履歴: `%APPDATA%\waypoint\history.json` (9.5.2)
- 7.6: 別名: `%APPDATA%\waypoint\aliases.json` (9.30)
- 7.7: `shared.json`: 保存時に `settings` を `%APPDATA%\waypoint\shared.json` へも書く。起動時にあれば `config.json` の `settings` を上書きする。`items` と `variables` は含めない
- 7.8: 存在しないパスの自動削除: 起動時と 10 分ごとに `folder` / `file` を確かめ、ドライブや共有のルートはあるのに対象が無い項目を削除する。ルートが見えない項目は残す
  - 管理画面の Favorites タブで切り替える。`settings.pruneMissingItems` (既定 `true`) に保存し、`false` のときは削除しない
  - 削除する前の `config.json` を `config.pruned.bak` として同じフォルダに 1 世代残す。退避できないときは削除しない
  - 削除した項目の名前とパスをログに書く
  - 削除した件数と先頭の項目名をトレイ通知で知らせる

## 8. 常駐

- 8.1: 起動するとトレイに常駐する
- 8.2: トレイの左クリックで Quick Launch を開く。右クリックのメニューは、設定を開く / 設定を再読み込み / Azure DevOps の更新 / 自動実行の切り替え / ログを開く / Help / 終了。バージョンを表示し、設定の読み込み失敗・ホットキーの登録失敗・Azure DevOps の更新状況があれば先頭に警告を出す
- 8.3: 二重起動しない。2 つ目は既存プロセスに Quick Launch を開かせて終わる
- 8.4: Windows 起動時の自動実行を、トレイのメニューで切り替えられる。状態はレジストリに持ち、設定ファイルには書かない

---

## 9. Quick Launch

### 表示

- 9.1: ホットキー (既定 `Alt+Space`) で開く
  - 9.1.1: 何も入力していない一覧は区分見出し付きで、区分ごとに上位 6 件を出す。区分は Recent・Folders・Open windows・Bookmarks・Browser history・Apps。Recent は Quick Launch で選んだ候補 (9.5.2 の使用履歴) を、最後に選んだのが新しい順に並べる。空の区分は出さない
    - Settings → Quick Launch → Empty list sections で、出す区分をチェックで選び、Move up / Move down で順序を変える。既定は上に挙げた順で、すべて表示
    - `quickLaunch.listSections` に表示する区分だけを順に保存する (`recent` / `folders` / `openWindows` / `bookmarks` / `history` / `apps`)。項目が無い設定は既定順で全区分を出す
- 9.11: 黒基調。選択行は青、検索語に一致した部分は下線付き太字
- 9.12: 各行はアイコン・名前・パンくず・パス。右端に色付きの種別バッジを置き、選択中も同じ種別を表示する。下端に Enter の動作、ほかに使えるキー、選択位置 (`3 / 24`)
- 9.12.2: 表示件数は 12〜24 (既定 12)
- 9.12.1: 表示するモニターは `primary` (既定) か `cursor`。作業領域の中央に出す

### 検索

- 9.2: 入力すると、登録項目・Recent / Frequent Folders・開いているウィンドウ・ブックマーク・アプリをまとめて検索する
- 9.3: 名前とパンくずに大文字小文字を無視して部分一致。空白区切りは AND
- 9.4: パスも検索対象にできる (設定)
- 9.5: 並び順は 完全一致 → 先頭一致 → 単語境界 → 部分一致 → パンくず → パス → あいまい一致。同点はメニュー順
  - 9.5.1: プレフィックスなしの通常検索に、開いているブラウザーのタブも含める。既定では、すべての検索語がタイトルに連続して見つかるウィンドウ、同じ条件に当てはまるタブ、その他の候補の順に並べる。別名の完全一致は先頭に出す
  - 9.5.2: 一致の段が同じ候補は、使用履歴で並べる (あいまい一致どうしは、一致の点数が高い順を先に適用し、同点を使用履歴で並べる)。使用回数の多い順、同数なら最後に選んだのが新しい順、選んだことの無い候補はその後ろにメニュー順で並べる。一致の段は使用履歴より優先する (よく使う候補でも、部分一致なら先頭一致の下に出る)
  - 9.5.3: Settings → Quick Launch → Default search ranking で、文字を入力した通常検索の並び順を選ぶ。Open windows and tabs first は 9.5.1 の既定順、Best match first は 9.5 の一致順を使う。Custom では名前の完全一致を先に出し、名前の先頭・単語境界・部分一致を設定した種類順に並べる。同じ種類の中と、パンくず・パス・あいまい一致以降は 9.5 と 9.5.2 の順を使う。どの設定でも別名の完全一致を先頭に出す
    - Custom の順は Move up / Move down で変更する。初期順はウィンドウ、タブ、フォルダ、ファイルとシェル項目、ブックマーク、アプリ、waypoint のコマンド、Windows 設定、Azure DevOps。設定に無い種類は初期順で末尾に補う
    - `quickLaunch.searchRanking` (`openTargetsFirst` / `bestMatchFirst` / `custom`) と `quickLaunch.searchSourceOrder` に保存する。空欄の一覧、プレフィックス検索、パス入力には適用しない
    - Azure DevOps が有効なら、通常検索にキャッシュ済みの PR・Work Item と設定済みのプロジェクトを含める。候補はメモリ上の索引から検索する。Pipeline のライブ検索や作成は `az ` で行う
    - Quick Launch で選んだ候補を `history.json` に記録する。開いているウィンドウ (`w `) はプロセスをまたいでハンドルが変わるため記録しない
    - 最後に選んでから 1 年たった候補は履歴から外す。上限は 5000 件で、超えた分は最後に選んだのが古いものから外す
    - Recent / Frequent Folders (エクスプローラーで開いたフォルダの履歴) とは別のデータで、互いに影響しない
  - 9.5.4: 検索語ごとに、選んだ候補と回数を覚える。同じ検索語を入力したとき、一致の段が同じ候補の中では、その検索語で選んだ回数の多い順に並べ、同数なら最後に選んだのが新しい順にする。その検索語で選んだことの無い候補は、その後ろに 9.5.2 の順で並べる
    - あいまい一致どうしでも、一致の点数より先に適用する。一致の段と、9.5.3 のウィンドウ・タブや種類の優先は変えない
    - 検索語は大文字小文字と余分な空白の差を無視し、全体が同じときだけ使う (`doc` での選択は `do` や `docs` の並びに影響しない)。1 文字の検索語は覚えない
    - 対象は通常検索と `b ` `h ` `a ` `ps ` `ed ` `ws `。プレフィックスごとに別々に覚える。パス入力と、`f ` `az ` `??` など他のプレフィックスの入力は覚えない。`Ctrl+K` で別の開き方を選んだときも、一覧で選んだ候補を数える
    - `quick_launch_history.json` の `query_picks` に検索語を平文で保存する。1 年使わない組は外し、上限の 2000 組を超えた分は最後に選んだのが古いものから外す
- 9.6: `showBranch` のフォルダは Git ブランチ名を右端に出す
- 9.27: かなだけの名前は、ローマ字・ひらがな・カタカナのどれで打っても一致する (`disuko-do` → 「ディスコード」)

### キー

| キー | 動作 |
|---|---|
| `Up` `Down` `Home` `End` `PageUp` `PageDown` | 選択を移す |
| `Enter` | 実行 |
| `Esc` / フォーカスが外れる | 閉じる |
| `Shift+Enter` / `Ctrl+Enter` | フォルダを `newWindow` / `reuse` で開く |
| `Ctrl+Shift+Enter` (9.8.1) | 選んだ候補を設定に登録する。対象はフォルダ・ファイル・`f ` の結果・アプリ。登録済みなら何もしない |
| `Ctrl+C` (9.8.2) | パス (URL の候補なら URL) をコピー |
| `Ctrl+E` (9.8.3) | エクスプローラーで選択表示 |
| `Ctrl+Alt+Enter` (9.8.4) | 管理者として実行。対象はアプリと `f ` の結果 |
| `Ctrl+W` (9.8.5) | 選んだウィンドウを閉じる。Quick Launch は開いたまま |
| `Tab` (9.26) | 選んだフォルダの中へ潜る |
| `F2` (9.30) | 選んだ候補に別名を付ける |
| `Ctrl+K` (9.33) | 選んだ候補に使える操作の一覧を開く |

### プレフィックス

入力の先頭に置くと、検索対象を絞る。

| 入力 | 対象 | Enter | 無効化の設定 | 番号 |
|---|---|---|---|---|
| `b ` | Chrome / Edge のブックマーク | ブラウザで開く | `includeBookmarks` | 9.13 |
| `h ` | Chrome / Edge の閲覧履歴と、Office で最近使ったファイル | ブラウザ / Office アプリで開く | `includeBrowserHistory` | 9.17 |
| `t ` | Chrome / Edge の開いているタブ | タブへ切り替え | — | 9.17.1 |
| `a ` | スタートメニューのアプリ | 起動 | `includeApps` | 9.14 |
| `w ` | 開いているウィンドウ | 切り替え | `includeOpenWindows` | 9.15 |
| `k ` | 実行中のプロセス | 確認なしで終了 | — | 9.15.2 |
| `ps ` | フォルダ | PowerShell 7 (Windows Terminal) で開く | — | 9.15.1 |
| `ed ` | フォルダ | エディターで開く | — | 9.15.3 |
| `cc ` | フォルダ | Claude Code を起動 | — | 9.15.4 |
| `cx ` | フォルダ | Codex CLI を起動 | — | 9.15.5 |
| `cs ` | Claude Code / Codex の過去セッション | 再開 | — | 9.15.6 |
| `vs ` | VS Code / Cursor の最近のワークスペース | そのエディターで開く | `includeEditorWorkspaces` | 9.23 |
| `ws ` | Windows の設定ページと旧コントロールパネル | 開く | `includeWindowsSettings` | 9.29 |
| `f ` | Everything の検索結果 | 開く | `includeEverything` | 9.16 |
| `??` | Web 検索 | 検索結果を開く | `includeWebSearch` | 9.21 |
| `al ` | 付けた別名の一覧 | 実行 | — | 9.30.1 |
| `az ` | Azure DevOps | Web ページを開く | `azureDevops.enabled` | 9.18 |

閲覧履歴と Everything は、プレフィックスを付けたときだけ検索する。

9.31: 入力が `?` の 1 文字だけのときは、上の表のプレフィックスを候補として一覧する。各行に入力・対象・Enter の動作を出し、無効化したプレフィックスは出さない。候補を選ぶと入力欄がそのプレフィックス (`b ` など) に置き換わり、検索を続けられる。続けて `?` を打つと `??` の Web 検索になる。

### 各プレフィックスの補足

- `b ` `h `: 同じ URL は 1 件にまとめる (http/https、末尾の `/`、トラッキング用クエリの差を無視)。`http` / `https` 以外の URL は開かない
- `h ` の Office: Excel / PowerPoint / Word の MRU (`HKCU\Software\Microsoft\Office\16.0\<App>\File MRU` と `User MRU\<アカウント>\File MRU`) をインデックス更新時にだけ読む (`src/office_recent.rs`)。テンプレートの MRU は読まない。閲覧履歴と合わせて最終利用の新しい順に並べ、同じファイルは 1 件に畳む。ローカルパスは既定ハンドラーで、SharePoint / OneDrive の URL は `ms-excel:ofe|u|<URL>` などの URI スキームでデスクトップアプリに開かせる。存在確認はしない。有効・無効は `includeBrowserHistory` に従う
- `t `: ブラウザ拡張 (Waypoint Tab Bridge) が要る。未導入なら導入案内を開く候補を 1 件出す。タブの情報は保存しない
  - 拡張はタブの作成・削除・URL とタイトルの変更・読み込み完了・切り替え・移動・ウィンドウ間の移動・ID の差し替え (`onReplaced`) のたびに、全タブの一覧を常駐部へ送る
  - 常駐部は Quick Launch を開くたびに、拡張へ一覧の取り直しを頼む。依頼は別スレッドから投げ、表示を待たせない。届いた一覧が前と違えば候補を差し替え、`t ` の表示中なら結果も更新する。送信の失敗やイベントの取りこぼしで一覧が古くなっても、次に開いたときに直る
- `w `: タイトルとプロセス名で探す (`w chrome`)
- `k `: waypoint 自身は出さない。終了に失敗してもエラーは出さない
  - 終了するとログオン中の操作を続けられなくなるプロセスは候補に出さない。対象は `explorer.exe` `dwm.exe` `csrss.exe` `winlogon.exe` `wininit.exe` `lsass.exe` `services.exe` `smss.exe` `svchost.exe` `sihost.exe` `ctfmon.exe` と、PID 4 の `System`。一覧は固定で、設定では変えられない
- `ps `: `wt.exe -d <folder> pwsh`。無ければ Windows PowerShell
- `ed `: `editorCommand` (既定 `code`) にフォルダを渡す
- `cc `: フォルダを選ぶと `cc <folder> ` まで補完する。続けてセッション名 (省略可、空白不可) を打って Enter で起動する
- `cx `: フォルダを選ぶとすぐ起動する
- `cs `: 新しい順に並べる。Claude Code は `claude --resume <id>`、Codex は `codex resume <id>` で再開する。タイトルの無いセッションは出さない
- `vs `: リモートは `Remote` タグで区別する。Insiders・VSCodium・Windsurf は対象外
- `f `: `Alt+C` (大文字小文字) / `Alt+W` (単語単位) / `Alt+R` (正規表現) を切り替えられる。Everything が無ければ 0 件
- `ws `: 約 90 件の静的な表 (`ms-settings:` のページと、環境変数・ネットワーク接続・デバイスマネージャーなど `ms-settings:` で開けない画面) から探す。日本語の画面名でも一致する。プレフィックスなしでは英語の名前だけで照合する。存在確認はしない。お気に入り登録と管理者実行の対象外。設定値のオン/オフ切り替えは扱わない
  - すべての設定候補の行頭に、画面の用途を表すアイコンを表示する。候補とアイコンの対応は静的な表に持ち、通常検索でも同じアイコンを使う
- `??`: `?? rust` で検索する。空なら検索エンジンのトップを開く。エンジンは Google (既定) / Bing / DuckDuckGo / Brave

### 別名 (9.30)

候補に別名 (エイリアス) を付けると、別名を打つだけでその候補を 1 行目に出せる。

- 対象: 使用履歴を記録する候補 (フォルダ・ファイル・アプリ・URL (ブックマーク・閲覧履歴・Azure DevOps)・`ws ` の設定ページ・`f ` の結果・`ps ` / `ed ` のフォルダ) と、開いているウィンドウ (`w `)・ブラウザタブ (`t `)
- ウィンドウ・タブの別名はメモリだけに保持する。設定時に選んだウィンドウ・タブへ切り替え、閉じた対象は別名の検索結果から外す。タブは同じ接続の同じタブ ID をたどる。対象が消えても、同名のウィンドウや同じ URL のタブへ付け替えたり、新しく開いたりしない
- 付け方: 候補を選んで `F2` を押すと、検索欄が別名の入力欄に変わる。空白区切りで複数書ける。`Enter` で保存、`Esc` で取り消して元の入力へ戻る。空で保存するとその候補の別名をすべて外す
- 別名は大文字小文字を区別しない。`\` `/` `:` を含むものと `?` で始まるものは保存しない (パス入力と `??` に重なるため)。同じ別名を複数の候補に付けてよい
- 照合: 入力が空白を含まない 1 語のときだけ使う。プレフィックス付きの入力とパス入力では使わない
  - 入力全体が別名と一致した候補を 1 行目に出す。複数あれば使用頻度順
  - 別名が入力で始まる候補は、名前の前方一致と同じ段に並べる (名前が前方一致した候補の直後)
  - 候補は別名を付けたときの内容を保存しておき、索引に同じ候補があればそちらの表示名・状態を使う
- 即時実行はしない。1 行目に出すだけで、実行は `Enter`
- ウィンドウ・タブ以外の別名は、確定したときに `%APPDATA%\waypoint\aliases.json` へ同期で保存する
- 管理画面での編集は対象外。一覧と削除は `al ` で行う (9.30.1)
- 9.30.1: `al ` は別名を付けた候補を一覧する。各行に別名と対象を出し、`al ` の後ろの語で別名と名前を絞り込む。`Enter` で実行、`F2` で別名を編集する (空で保存すると外れる)。対象が消えたウィンドウ・タブは出さない

### 計算 (9.32)

- 入力全体が数式のとき、計算結果を 1 行目に出す。数式は数値・`+` `-` `*` `/` `%` `^`・括弧・空白だけでできていて、数値を 2 つ以上と演算子を 1 つ以上含むものとする (`12` や `-3` だけでは出さない)
- `Enter` で結果をクリップボードへコピーして閉じる。`Ctrl+C` も同じ
- 0 での割り算など計算できない式では候補を出さない。他の候補はいつもどおり 2 行目以降に出す
- 結果は使用履歴に記録しない。プレフィックス付きの入力とパス入力では計算しない
- 単位・通貨の換算と関数 (`sqrt` など) は対象外

### 操作の一覧 (9.33)

- 候補を選んで `Ctrl+K` を押すと、その候補に使える操作を一覧に出す。各行に操作名と、同じ操作を直接呼ぶキー (`Ctrl+C` など) を出す
- 並べる操作は候補の種別で決める。例: フォルダなら開く・新しいウィンドウで開く・元ウィンドウで開く・中へ潜る・パスをコピー・エクスプローラーで表示・PowerShell で開く・エディターで開く・お気に入りに登録・別名を付ける。アプリなら起動・管理者として実行・パスをコピー・エクスプローラーで表示
- 操作を選んで `Enter` で実行する。`Esc` か `Ctrl+K` で一覧を閉じて元の検索結果へ戻る
- 一覧の中は文字入力で絞り込める
- 既存のキー (表「キー」) は変えない。一覧は、キーを覚えていない操作にたどり着く手段として足す

### パス入力

- 9.24: `C:\` や `\\server` で始まる入力は、そのパスを開く候補を先頭に出す
- 9.25: パス入力中の `Tab` はサブフォルダ名を補完する。もう一度 `Tab` / `Shift+Tab` で候補を巡る。それ以外の `Shift+Tab` は 1 階層上へ
- 9.26: フォルダ候補で `Tab` を押すと、その中のサブフォルダを一覧する

### 固定の候補

| 候補 | 動作 | 番号 |
|---|---|---|
| Settings | 管理画面を開く | 9.20 |
| Help | 機能一覧のページ (`help\index.html`) をブラウザで開く | 9.22 |
| Edit Bookmarks | Edge お気に入りの編集画面を開く | 9.28 |

---

## 設定ファイルの形式

```json
{
  "version": 1,
  "variables": {
    "Proj": "D:\\work\\projects"
  },
  "settings": {
    "quickLaunch": {
      "hotkey": "Alt+Space",
      "includeRecentFolders": true,
      "includeFrequentFolders": true,
      "includeOpenWindows": true,
      "includeBookmarks": true,
      "includeBrowserHistory": true,
      "includeApps": true,
      "includeEditorWorkspaces": true,
      "includeEverything": true,
      "includeWebSearch": true,
      "includeWindowsSettings": true,
      "webSearchEngine": "google",
      "azureDevops": { "enabled": true, "projects": [] },
      "includeAzureRecent": true,
      "searchPaths": false,
      "editorCommand": "code",
      "visibleResults": 12,
      "monitor": "primary"
    },
    "pruneMissingItems": true
  },
  "items": [
    { "type": "folder", "name": "waypoint", "path": "{Proj}\\waypoint", "open": "reuse", "showBranch": true },
    { "type": "separator", "name": "開発" },
    {
      "type": "submenu",
      "name": "ビルド出力",
      "items": [
        { "type": "folder", "name": "Debug", "path": "{Proj}\\waypoint\\target\\debug" }
      ]
    },
    { "type": "specialFolder", "name": "ダウンロード", "knownFolder": "Downloads" }
  ]
}
```

| フィールド | 対象 | 内容 |
|---|---|---|
| `type` | 全部 | `folder` / `file` / `specialFolder` / `shell` / `submenu` / `separator` |
| `name` | 全部 | 表示名 (`separator` は省略可) |
| `path` | `folder` `file` | パス。変数を使える |
| `knownFolder` | `specialFolder` | `Downloads`、`Desktop` など |
| `target` | `shell` | `ShellExecuteW` に渡す名前 (`shell:MyComputerFolder` など) |
| `items` | `submenu` | 子項目 |
| `open` | `folder` `specialFolder` | `newWindow` (既定) / `reuse` |
| `icon` | `folder` `file` | アイコンのパス |
| `showBranch` | `folder` `submenu` | Git ブランチ名を出す。`submenu` に付けると配下に効く |

`settings.quickLaunch` のフィールド:

| フィールド | 既定 | 内容 |
|---|---|---|
| `hotkey` | `Alt+Space` | Quick Launch を開くキー (9.1) |
| `includeRecentFolders` / `includeFrequentFolders` | `true` | Recent / Frequent Folders を通常検索に含める (9.2) |
| `includeOpenWindows` | `true` | 開いているウィンドウを含める (9.15) |
| `includeBookmarks` | `true` | `b ` とブックマークの通常検索 (9.13) |
| `includeBrowserHistory` | `true` | `h ` (9.17) |
| `includeApps` | `true` | `a ` とアプリの通常検索 (9.14) |
| `includeEditorWorkspaces` | `true` | `vs ` (9.23) |
| `includeEverything` | `true` | `f ` (9.16) |
| `includeWebSearch` | `true` | `??` (9.21) |
| `includeWindowsSettings` | `true` | `ws ` (9.29) |
| `webSearchEngine` | `google` | `google` / `bing` / `duckDuckGo` / `brave` |
| `azureDevops` | — | `az ` の設定 ([spec-azure.md](spec-azure.md)) |
| `includeAzureRecent` | `true` | `az ` の直後に最近開いた Azure 項目を出す (9.18.7) |
| `searchPaths` | `false` | パスも検索対象にする (9.4) |
| `editorCommand` | `code` | `ed ` で使うエディター (9.15.3) |
| `visibleResults` | `12` | 表示件数 12〜24 (9.12.2) |
| `monitor` | `primary` | `primary` / `cursor` (9.12.1) |
| `listSections` | 全区分 | 何も入力していない一覧に出す区分と順序 (9.1.1) |
| `searchRanking` | `openTargetsFirst` | 通常検索の並び順 (9.5.3) |
| `searchSourceOrder` | 初期順 | `searchRanking` が `custom` のときの種類の順 (9.5.3) |

`settings` 直下の `pruneMissingItems` (既定 `true`) は、存在しないパスの自動削除 (7.8) を切り替える。

---

## 非機能要件

| 項目 | 目標 |
|---|---|
| Quick Launch の表示 | ホットキーから 50ms 以内 |
| 打鍵ごとの検索 | 1 打鍵あたり 1ms 以内 (実機データ) |
| 常駐メモリ | 60MB 以下 |
| 起動 | ログオンから 1.5 秒以内にトレイ常駐 |
| DPI | Per-Monitor V2 |
| ダークモード | システムテーマに従う |
| パス長 | 260 文字超に対応 |
| ログ | `%APPDATA%\waypoint\log.txt` (起動・設定読み込み・エラー) |

測り方:

- 表示: ホットキーのメッセージ (`WM_HOTKEY` か低レベルフックからの通知) を受けた時点から、Quick Launch の最初の `WM_PAINT` を描き終えた時点まで。この区間を測る手段はまだ無い
- 打鍵ごとの検索: `cargo test --release --lib -- --ignored --nocapture bench_` の実機データのベンチで測る。合成データ (実機の 20 倍以上の規模) の値では判断しない
- 起動: `--startup-timing` を付けて起動し、ログに出る区間の時間で測る
