# The first-run tour in Japanese (日本語, です・ます体), a machine draft translated from en.ftl.
# Numbers are written with Western digits, as Japanese text does. Product and control names
# (Almend, Node, Hugging Face, Enter) stay as they are written on screen; the control names are
# quoted with 「」 where a sentence names one.

# What the controls the tour points at are called on screen. The rest of the app is not
# translated yet, so these are the app's own labels in every language.
control-download-model = Download model
control-open = Open
control-use-for-chat = Use for new chats
control-set-as-default = Set as default
control-chat = New chats
control-settings-path = Settings › About › Help and legal
control-skill-summarize = Summarize
control-skill-write-email = Write email

step-get-model =
    .label = モデルを入手
    .title = このコンピューターにモデルをダウンロード
    .text = おすすめのモデルで「{ control-download-model }」を選びます。モデルはこのデバイス上で動くため、入力した内容が外に出ることはありません。ダウンロード時にはHugging Faceに接続しますが、チャットがそこに送られることはありません。代わりに、プロバイダーのキーを追加することもできます。
    .waiting = 「{ control-download-model }」を選ぶのを待っています。
    .where = モデルを表示

step-choose-model =
    .label = チャット用に選ぶ
    .title = チャット用に選ぶ
    .text = モデルの準備ができました。Almendが勝手にモデルを選ぶことはないので、「{ control-chat }」用のデフォルトのモデルに設定して、チャットの回答に使います。
    .waiting = 選択するのを待っています。
    .where = モデルを表示

step-first-message =
    .label = 最初のメッセージを送る
    .title = 最初のメッセージを送る
    .text = 自由に入力するか、「項目を追加したりチェックを入れたりできる、シンプルなToDoリストのWebページを作ってください。」と入力してみましょう。送信するにはEnterキーを押します。メッセージは、選んだモデルに送られます。Almendが代わりに何かを送ることはありません。
    .waiting = 送信するのを待っています。
    .where = メッセージ欄を表示

step-open-artifact =
    .label = アーティファクトを開く
    .title = アーティファクトを開く
    .text = そのカードがアーティファクトです。ページや図、ドキュメントのように、手元に残しておけるものを指します。「{ control-open }」を選ぶと、チャットの横に表示されます。アーティファクトは隔離されたフレーム内で動作し、変更を依頼するたびにバージョンとして残るので、いつでも戻せます。
    .waiting = 開くのを待っています。
    .where = チャットを表示

step-projects =
    .label = チャットとプロジェクト
    .title = チャットとプロジェクト
    .text = プロジェクトは、関連するチャットをひとつにまとめ、そのすべてに適用される指示とファイルを持てます。チャットはすべて、このコンピューターに保存されます。
    .where = プロジェクトを表示

step-tools =
    .label = ツールと承認
    .title = ツールと承認
    .text = ツールを使うと、モデルは文章を書くだけでなく、ファイルの読み取りなどもできるようになります。Almendはツールが動く前に確認を求めるので、1回だけ許可することも、拒否することもできます。ツールサーバーはここで追加します。
    .where = ツールを表示

step-approval =
    .label = 承認を見る
    .title = 今のが承認です
    .text = ツールが動く前に、Almendが確認しました。選択した内容は、このカードに記録されています。
    .where = チャットを表示

step-memory =
    .label = メモリ
    .title = メモリ
    .text = Almendは、大切なことを覚えておけます。覚えた内容は短い一覧で、読むことも変更することもできます。健康に関する情報、お金に関すること、ID番号、パスワードは決して保存しません。
    .where = メモリを表示

step-skills =
    .label = スキル
    .title = スキル
    .text = スキルは、ひとつのチャットでのAlmendの動き方を変えます。たとえば「{ control-skill-summarize }」や「{ control-skill-write-email }」です。ここで管理し、メッセージ欄で選んで使います。
    .where = スキルを表示

step-dictate =
    .label = 音声入力
    .title = 声で入力
    .text = マイクを選ぶか、そのショートカットを使って話します。話した内容はメッセージ欄に入るだけで、送信はされません。内容を読み、修正してから、Enterキーで送信します。音声は、このコンピューター上でテキストに変換されます。初回のみ、音声モデルをダウンロードしていただく必要があります。
    .where = メッセージ欄を表示

step-node =
    .label = お使いのNode
    .title = お使いのNode
    .text = Nodeは、お持ちのマシンで動くAlmendです。デバイス間でチャットの同期を保ち、アプリを閉じている間もジョブを実行します。{ $plan }に含まれ、14日間の試用期間があります。Nodeがなくても、Almendはすべての機能を問題なく使えます。
    .where = デバイス設定を表示

choose-model-button = モデルの準備ができました。Almendが勝手にモデルを選ぶことはないので、<strong>{ control-use-for-chat }</strong>を選んで、チャットの回答に使います。
choose-model-menu = モデルの準備ができました。Almendが勝手にモデルを選ぶことはないので、<strong>{ control-set-as-default }</strong>を開き、<strong>{ control-chat }</strong>を選んで、チャットの回答に使います。

start-title = Almendへようこそ
start-body = Almendは、お使いのコンピューターで動くAIワークスペースです。チャット、プロジェクト、ファイルはここに残ります。Almendのアカウントも、Almendのサーバーもなく、Almendが利用状況のデータを収集することもありません。
start-tour = 実際のアプリで、短いツアーを体験しましょう。操作する場所をお見せしますので、実際に試してみてください。操作するとツアーが先に進みます。所要時間は数分で、ダウンロードはバックグラウンドで実行でき、いつでも中断できます。
start-help = Almendでは、ご自身で選んだAIモデルとチャットできます。このコンピューターで動くモデルか、キーを追加したプロバイダーのモデルです。回答は誤っていたり、事実と異なっていたりすることがあるため、重要な内容は確認してください。Almendはツアーの進み具合を、このコンピューター上にだけ記憶します。
start-take = ツアーを始める
start-not-now = 今はしない

card-heading = はじめに
card-show-checklist = チェックリストを表示
card-collapse-checklist = チェックリストを折りたたむ
card-hide = 「はじめに」を非表示
card-progress = 基本項目{ $of }件中{ $done }件が完了
card-all-done = 基本項目はすべて完了しました。
card-essentials = 基本
card-explore = 探索
card-start-tour = ツアーを始める
card-done = 完了
card-next = 次はこちら
card-later = あとで：{ $reason }
card-downloading = ダウンロード中
card-downloading-percent = ダウンロード中 · { $percent }%
card-reason-needs-model = モデルが必要
card-reason-needs-artifact = アーティファクトが必要
card-reason-when-tool-asks = ツールが確認を求めたとき

coach-step = ステップ{ $n }/{ $of }
coach-back = 戻る
coach-next = 次へ
coach-skip-for-now = 今はスキップ
coach-skip-tour = ツアーをスキップ

toast-cant-read = ツアーの進み具合を読み取れませんでした。
toast-cant-save = ツアーの進み具合を保存できませんでした。
toast-stopped = ツアーを中断しました。「{ control-settings-path }」からもう一度見られます。チェックリストはサイドバーにあります。
toast-hidden = 「はじめに」を非表示にしました。再び表示するには、「{ control-settings-path }」を開きます。
toast-undo = 元に戻す

settings-take = ツアーを始める
settings-replay = ツアーをもう一度見る
settings-about = 実際のアプリを使った短いガイドです。モデルの入手、メッセージの送信、アーティファクトを開くところまで体験できます。ツアーが代わりに何かを操作したり、変更したりすることはありません。Almendは進み具合を、このコンピューターにだけ記憶します。
