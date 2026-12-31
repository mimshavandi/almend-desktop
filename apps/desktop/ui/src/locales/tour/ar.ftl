# The first-run tour in Arabic (العربية الفصحى، خطاب المفرد المذكر), translated from en.ftl. Right to left.
# Numbers are written in Arabic-Indic digits. Product and control names (Almend, Node,
# Hugging Face, Enter) stay as they are written on screen.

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
    .label = احصل على نموذج
    .title = نزّل نموذجًا لهذا الحاسوب
    .text = اختر { control-download-model } على النموذج الموصى به. يعمل على هذا الجهاز: لا شيء تكتبه يغادره. يتصل التنزيل بـ Hugging Face؛ ولا تُرسَل دردشاتك إليه أبدًا. أو أضف مفتاح مزوّد بدلًا من ذلك.
    .waiting = في انتظار أن تختار { control-download-model }.
    .where = إظهار النماذج

step-choose-model =
    .label = اختره للدردشة
    .title = اختره للدردشة
    .text = نموذجك جاهز. لا يختار Almend نموذجًا نيابةً عنك أبدًا، لذا عيّنه افتراضيًا لمهمة { control-chat } ليجيب به عن الدردشات.
    .waiting = في انتظار أن تختاره.
    .where = إظهار النماذج

step-first-message =
    .label = أرسل رسالتك الأولى
    .title = أرسل رسالتك الأولى
    .text = اكتب شيئًا، أو جرّب «أنشئ صفحة ويب بسيطة لقائمة مهام أستطيع أن أضيف إليها عناصر وأضع علامة عليها عند إنجازها.» اضغط Enter للإرسال. تذهب الرسالة إلى النموذج الذي اخترته. لا يرسل Almend أي شيء نيابةً عنك.
    .waiting = في انتظار أن ترسلها.
    .where = إظهار مربع الرسالة

step-open-artifact =
    .label = افتح الأرتيفاكت
    .title = افتح الأرتيفاكت
    .text = تلك البطاقة أرتيفاكت: شيء تحتفظ به، مثل صفحة أو مخطط أو مستند. اختر { control-open } لتراه بجانب الدردشة. يعمل داخل إطار معزول، وكل تغيير تطلبه يصبح نسخة يمكنك الرجوع إليها.
    .waiting = في انتظار أن تفتحه.
    .where = إظهار الدردشة

step-projects =
    .label = الدردشات والمشاريع
    .title = الدردشات والمشاريع
    .text = يجمع المشروع الدردشات المترابطة معًا، مع تعليمات وملفات تنطبق عليها كلها. تُحفَظ كل دردشة على هذا الحاسوب.
    .where = إظهار المشاريع

step-tools =
    .label = الأدوات والموافقات
    .title = الأدوات والموافقات
    .text = تتيح الأدوات للنموذج أن يفعل أكثر من الكتابة، مثل قراءة ملف. يسأل Almend قبل أن تعمل أداة، ويمكنك السماح بها مرة واحدة أو رفضها. أضف خوادم الأدوات هنا.
    .where = إظهار الأدوات

step-approval =
    .label = شاهد موافقة
    .title = كانت تلك موافقة
    .text = سأل Almend قبل أن تعمل الأداة، ويُسجَّل اختيارك على هذه البطاقة.
    .where = إظهار الدردشة

step-memory =
    .label = الذاكرة
    .title = الذاكرة
    .text = يستطيع Almend أن يتذكر ما يهمك، في قائمة قصيرة يمكنك قراءتها وتغييرها. لا يحفظ أبدًا تفاصيل صحية أو أمورًا مالية أو أرقام هوية أو كلمات مرور.
    .where = إظهار الذاكرة

step-skills =
    .label = المهارات
    .title = المهارات
    .text = تغيّر المهارة طريقة عمل Almend في دردشة واحدة، مثل { control-skill-summarize } أو { control-skill-write-email }. أدِرها هنا، ثم اختر واحدة في مربع الرسالة.
    .where = إظهار المهارات

step-dictate =
    .label = أملِ
    .title = أملِ بصوتك
    .text = اختر الميكروفون، أو استخدم اختصاره، وتحدّث. تذهب كلماتك إلى مربع الرسالة ولا يُرسَل شيء: تقرؤها وتغيّرها ثم تضغط Enter. يُحوَّل الكلام إلى نص على هذا الحاسوب. في المرة الأولى يطلب منك Almend تنزيل نموذج كلام.
    .where = إظهار مربع الرسالة

step-node =
    .label = Node الخاص بك
    .title = Node الخاص بك
    .text = الـ Node هو Almend يعمل على جهاز تملكه. يُبقي دردشاتك متزامنة بين أجهزتك وينفّذ مهام أثناء إغلاق التطبيق. هو جزء من { $plan }، مع تجربة مدتها ١٤ يومًا. يعمل Almend بالكامل من دونه.
    .where = إظهار إعدادات الأجهزة

choose-model-button = نموذجك جاهز. لا يختار Almend نموذجًا نيابةً عنك أبدًا، لذا اختر <strong>{ control-use-for-chat }</strong> ليجيب به عن الدردشات.
choose-model-menu = نموذجك جاهز. لا يختار Almend نموذجًا نيابةً عنك أبدًا، لذا افتح <strong>{ control-set-as-default }</strong> واختر <strong>{ control-chat }</strong> ليجيب به عن الدردشات.

start-title = مرحبًا بك في Almend
start-body = Almend مساحة عمل بالذكاء الاصطناعي تعمل على حاسوبك. تبقى دردشاتك ومشاريعك وملفاتك هنا: لا يوجد حساب Almend ولا خادم Almend، ولا يجمع Almend أي بيانات استخدام.
start-tour = خذ جولة قصيرة في التطبيق الحقيقي. أشير إلى عنصر تحكم، وتجرّبه أنت، وتنتقل الجولة عندما تفعل. تستغرق بضع دقائق، ويمكن أن يستمر التنزيل في الخلفية، ويمكنك التوقف في أي وقت.
start-help = يتيح لك Almend الدردشة مع نماذج الذكاء الاصطناعي التي تختارها: نموذج يعمل على هذا الحاسوب، أو مزوّد تضيف له مفتاحًا. قد تكون إجاباتها خاطئة أو مختلَقة، فتحقّق من كل ما هو مهم. يتذكر Almend أين وصلت في الجولة، على هذا الحاسوب فقط.
start-take = خذ الجولة
start-not-now = ليس الآن

card-heading = البدء
card-show-checklist = إظهار القائمة
card-collapse-checklist = طيّ القائمة
card-hide = إخفاء البدء
card-progress = { $done } من { $of } أساسيات منجزة
card-all-done = الأساسيات منجزة.
card-essentials = الأساسيات
card-explore = استكشف
card-start-tour = ابدأ الجولة
card-done = تم
card-next = الخطوة التالية
card-later = لاحقًا: { $reason }
card-downloading = جارٍ التنزيل
card-downloading-percent = جارٍ التنزيل · { $percent }٪
card-reason-needs-model = يحتاج إلى نموذج
card-reason-needs-artifact = يحتاج إلى أرتيفاكت
card-reason-when-tool-asks = عندما تطلب أداة ذلك

coach-step = الخطوة { $n } من { $of }
coach-back = رجوع
coach-next = التالي
coach-skip-for-now = تخطَّ حاليًا
coach-skip-tour = تخطَّ الجولة

toast-cant-read = تعذّرت قراءة موضع الجولة.
toast-cant-save = تعذّر حفظ موضع الجولة.
toast-stopped = توقفت الجولة. أعدها من { control-settings-path }. قائمتك في الشريط الجانبي.
toast-hidden = أُخفي البدء. ستجده في { control-settings-path } إن أردت استعادته.
toast-undo = تراجع

settings-take = خذ الجولة
settings-replay = أعد الجولة
settings-about = جولة قصيرة في التطبيق الحقيقي: احصل على نموذج، أرسل رسالة، افتح أرتيفاكت. لا تغيّر أي شيء لك. يتذكر Almend أين وصلت، على هذا الحاسوب فقط.
