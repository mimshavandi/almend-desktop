# The first-run tour in Persian (فارسی، شما محترمانه), translated from en.ftl. Right to left.
# Numbers are written in Persian digits. Words are joined with the zero-width non-joiner (U+200C)
# as Persian writes them (می‌شود, مدل‌ها).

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
    .label = یک مدل بگیرید
    .title = یک مدل برای این رایانه دانلود کنید
    .text = روی مدل پیشنهادی، { control-download-model } را انتخاب کنید. این مدل روی همین دستگاه اجرا می‌شود: هیچ چیزی که می‌نویسید از آن بیرون نمی‌رود. دانلود با Hugging Face تماس می‌گیرد؛ گفتگوهای شما هرگز به آنجا فرستاده نمی‌شود. یا به‌جای آن یک کلید ارائه‌دهنده اضافه کنید.
    .waiting = منتظر است تا { control-download-model } را انتخاب کنید.
    .where = نمایش مدل‌ها

step-choose-model =
    .label = آن را برای گفتگو انتخاب کنید
    .title = آن را برای گفتگو انتخاب کنید
    .text = مدل شما آماده است. Almend هرگز به جای شما مدلی انتخاب نمی‌کند، پس آن را برای وظیفهٔ { control-chat } به‌عنوان پیش‌فرض تنظیم کنید تا به گفتگوها پاسخ دهد.
    .waiting = منتظر است تا آن را انتخاب کنید.
    .where = نمایش مدل‌ها

step-first-message =
    .label = نخستین پیام خود را بفرستید
    .title = نخستین پیام خود را بفرستید
    .text = چیزی بنویسید، یا «یک صفحهٔ وب ساده برای فهرست کارها بساز که بتوانم موردها را اضافه کنم و تیک بزنم.» را امتحان کنید. برای ارسال Enter را بزنید. پیام به مدلی که انتخاب کرده‌اید می‌رود. Almend هرگز چیزی را به جای شما نمی‌فرستد.
    .waiting = منتظر است تا آن را بفرستید.
    .where = نمایش کادر پیام

step-open-artifact =
    .label = آرتیفکت را باز کنید
    .title = آرتیفکت را باز کنید
    .text = آن کارت یک آرتیفکت است: چیزی که نگه می‌دارید، مانند یک صفحه، یک نمودار یا یک سند. { control-open } را انتخاب کنید تا آن را کنار گفتگو ببینید. در یک قاب ایزوله اجرا می‌شود و هر تغییری که بخواهید یک نسخه است که می‌توانید به آن برگردید.
    .waiting = منتظر است تا آن را باز کنید.
    .where = نمایش گفتگو

step-projects =
    .label = گفتگوها و پروژه‌ها
    .title = گفتگوها و پروژه‌ها
    .text = یک پروژه گفتگوهای مرتبط را کنار هم نگه می‌دارد، با دستورالعمل‌ها و فایل‌هایی که برای همهٔ آن‌ها اعمال می‌شود. هر گفتگو روی همین رایانه ذخیره می‌شود.
    .where = نمایش پروژه‌ها

step-tools =
    .label = ابزارها و تأییدها
    .title = ابزارها و تأییدها
    .text = ابزارها به مدل امکان می‌دهند بیش از نوشتن کار کند، مانند خواندن یک فایل. Almend پیش از آن‌که ابزاری کاری انجام دهد می‌پرسد، و می‌توانید یک‌بار اجازه دهید یا رد کنید. سرورهای ابزار را اینجا اضافه کنید.
    .where = نمایش ابزارها

step-approval =
    .label = یک تأیید را ببینید
    .title = این یک تأیید بود
    .text = Almend پیش از آن‌که ابزار کاری انجام دهد پرسید، و انتخاب شما روی این کارت ثبت می‌شود.
    .where = نمایش گفتگو

step-memory =
    .label = حافظه
    .title = حافظه
    .text = Almend می‌تواند آنچه برای شما مهم است را به یاد بسپارد، در فهرستی کوتاه که می‌توانید بخوانید و تغییر دهید. هرگز جزئیات سلامت، امور مالی، شماره‌های شناسایی یا گذرواژه‌ها را ذخیره نمی‌کند.
    .where = نمایش حافظه

step-skills =
    .label = مهارت‌ها
    .title = مهارت‌ها
    .text = یک مهارت شیوهٔ کار Almend را در یک گفتگو تغییر می‌دهد، مانند { control-skill-summarize } یا { control-skill-write-email }. آن‌ها را اینجا مدیریت کنید، سپس یکی را در کادر پیام انتخاب کنید.
    .where = نمایش مهارت‌ها

step-dictate =
    .label = دیکته
    .title = با صدای خود دیکته کنید
    .text = میکروفون را انتخاب کنید، یا از میانبر آن استفاده کنید، و صحبت کنید. سخنان شما به کادر پیام می‌روند و چیزی فرستاده نمی‌شود: آن‌ها را می‌خوانید، تغییر می‌دهید و Enter را می‌زنید. گفتار روی همین رایانه به متن تبدیل می‌شود. بار نخست، Almend از شما می‌خواهد یک مدل گفتار دانلود کنید.
    .where = نمایش کادر پیام

step-node =
    .label = Node شما
    .title = Node شما
    .text = Node یعنی Almend که روی دستگاهی که مال خودتان است اجرا می‌شود. گفتگوهای شما را بین دستگاه‌هایتان همگام نگه می‌دارد و وقتی برنامه بسته است کارها را اجرا می‌کند. این بخشی از { $plan } است، با دورهٔ آزمایشی ۱۴ روزه. Almend بدون آن هم کاملاً کار می‌کند.
    .where = نمایش تنظیمات دستگاه‌ها

choose-model-button = مدل شما آماده است. Almend هرگز به جای شما مدلی انتخاب نمی‌کند، پس <strong>{ control-use-for-chat }</strong> را انتخاب کنید تا به گفتگوها پاسخ دهد.
choose-model-menu = مدل شما آماده است. Almend هرگز به جای شما مدلی انتخاب نمی‌کند، پس <strong>{ control-set-as-default }</strong> را باز کنید و <strong>{ control-chat }</strong> را انتخاب کنید تا به گفتگوها پاسخ دهد.

start-title = به Almend خوش آمدید
start-body = Almend یک فضای کار هوش مصنوعی است که روی رایانهٔ شما اجرا می‌شود. گفتگوها، پروژه‌ها و فایل‌های شما همین‌جا می‌مانند: حساب Almend و سرور Almend وجود ندارد و Almend هیچ داده‌ای دربارهٔ استفاده جمع نمی‌کند.
start-tour = یک تور کوتاه در برنامهٔ واقعی بزنید. من به یک کنترل اشاره می‌کنم، شما آن را امتحان می‌کنید و تور با انجام آن ادامه می‌یابد. چند دقیقه طول می‌کشد، دانلود می‌تواند در پس‌زمینه ادامه یابد و هر زمان بخواهید می‌توانید متوقفش کنید.
start-help = Almend به شما امکان می‌دهد با مدل‌های هوش مصنوعی‌ای که انتخاب می‌کنید گفتگو کنید: مدلی که روی همین رایانه اجرا می‌شود، یا ارائه‌دهنده‌ای که برایش کلید اضافه می‌کنید. پاسخ‌های آن‌ها ممکن است نادرست یا ساختگی باشد، پس هر چیز مهم را بررسی کنید. Almend به یاد می‌سپارد در تور تا کجا رسیده‌اید، فقط روی همین رایانه.
start-take = تور را شروع کنید
start-not-now = حالا نه

card-heading = شروع کار
card-show-checklist = نمایش فهرست
card-collapse-checklist = جمع کردن فهرست
card-hide = پنهان کردن «شروع کار»
card-progress = { $done } از { $of } مورد اصلی انجام شده
card-all-done = موارد اصلی انجام شده‌اند.
card-essentials = موارد اصلی
card-explore = کاوش
card-start-tour = شروع تور
card-done = انجام شد
card-next = مورد بعدی
card-later = بعداً: { $reason }
card-downloading = در حال دانلود
card-downloading-percent = در حال دانلود · { $percent }٪
card-reason-needs-model = به یک مدل نیاز دارد
card-reason-needs-artifact = به یک آرتیفکت نیاز دارد
card-reason-when-tool-asks = وقتی ابزاری بپرسد

coach-step = مرحلهٔ { $n } از { $of }
coach-back = بازگشت
coach-next = بعدی
coach-skip-for-now = فعلاً رد شوید
coach-skip-tour = رد کردن تور

toast-cant-read = خواندن محل پیشرفت تور ممکن نبود.
toast-cant-save = ذخیرهٔ محل پیشرفت تور ممکن نبود.
toast-stopped = تور متوقف شد. آن را در { control-settings-path } دوباره اجرا کنید. فهرست شما در نوار کناری است.
toast-hidden = «شروع کار» پنهان شد. اگر آن را می‌خواهید، در { control-settings-path } است.
toast-undo = بازگردانی

settings-take = تور را شروع کنید
settings-replay = تکرار تور
settings-about = یک گشت کوتاه در برنامهٔ واقعی: یک مدل بگیرید، یک پیام بفرستید، یک آرتیفکت را باز کنید. چیزی را برای شما تغییر نمی‌دهد. Almend به یاد می‌سپارد تا کجا رسیده‌اید، فقط روی همین رایانه.
