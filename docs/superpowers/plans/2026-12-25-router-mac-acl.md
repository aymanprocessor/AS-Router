# Router MAC Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** برنامج ويندوز بـ Rust يضيف عناوين MAC إلى Wireless Access Control في راوتر DSL-224 ويحذفها، بنفس واجهة AS OCR Tools.

**Architecture:** المنطق في library بدون واجهة، ويُختبر على راوتر وهمي داخل الاختبارات. الواجهة `eframe` ترسل الطلبات إلى thread واحد عبر `mpsc`، فلا تتجمد النافذة ولا يصل للراوتر طلبان معًا.

**Tech Stack:** Rust 2024، `eframe` 0.38.1 (`glow`)، `ureq` 3.6، `windows-sys` 0.61، `unicode-bidi` 0.3، `anyhow` 1.

**Spec:** `docs/superpowers/specs/2026-12-25-router-mac-acl-design.md`

## Global Constraints

- راوتر DSL-224 بإصدار AF_1.00 فقط، والعنوان الافتراضي `192.168.1.1`.
- كلمة السر في الذاكرة فقط: لا ملف، ولا log، ولا `Debug`، ولا رسالة خطأ.
- عناوين IPv4 الخاصة فقط (`Ipv4Addr::is_private()`)، بدون proxy وبدون redirects.
- لا تظهر رسالة نجاح قبل قراءة `wlactrl.htm` من جديد وظهور التعديل فيها.
- لا يُرسل أي POST إذا كانت الصفحة بشكل غير متوقع.
- لا `unwrap()` أو `expect()` خارج الاختبارات. كل الألوان في `theme.rs`.
- مشروع `L:\DATA\AS OCR Tools` للقراءة فقط.
- لا تعديل على الراوتر الحقيقي قبل Task 6 وإذن المستخدم.

## Review Focus

1. الراوتر يرد 401 بعد دخول ناجح: رسالة خطأ والرجوع إلى Connection، بدون إعادة إرسال التعديل (Task 3).
2. الاتصال ينقطع بعد إرسال POST: الرسالة "not confirmed"، وليست نجاحًا ولا فشلًا مؤكدًا (Task 3).
3. اسم جهاز فيه HTML أو حروف عربية: يظهر كنص (Task 2).
4. لصق MAC بمسافات أو حروف صغيرة: يُقبل ويُوحّد (Task 1).
5. الكمبيوتر متصل بكابل وواي فاي معًا: القواعد تُطبق على كارت الواي فاي (Task 4).

---

### Task 1: المشروع وعنوان MAC

**Files:** Create `Cargo.toml`, `.gitignore`, `src/lib.rs`, `src/mac.rs`

**Interfaces:**
- Produces: `pub struct Mac([u8; 6])` (`Copy, Eq, Ord, Hash, Debug`)، `FromStr<Err = anyhow::Error>`، `Display` بصيغة `AA:BB:CC:DD:EE:FF`، `Mac::router_text(self) -> String` بصيغة `AABBCCDDEEFF`.

- [ ] **Step 1:** إنشاء المشروع `router-mac`، والـ binary باسم `RouterMac`، و`git init`.
- [ ] **Step 2:** اختبارات في `mac.rs`:
  - `accepts_every_format`: القيم `aa:bb:cc:dd:ee:f0` و`AA-BB-CC-DD-EE-F0` و`" aabbccddeef0 "` تعطي `router_text() == "AABBCCDDEEF0"`.
  - `rejects_wrong_addresses`: خطأ لكل من `""` و`AABBCC` و`GG:BB:CC:DD:EE:F0` و`FF:FF:FF:FF:FF:FF` و`01:00:5E:00:00:01` و`00:00:00:00:00:00`.
- [ ] **Step 3:** `cargo test mac` يفشل، ثم تنفيذ `Mac`، ثم `cargo test mac` ينجح.
- [ ] **Step 4:** Commit: `feat: parse MAC addresses`

### Task 2: قراءة صفحات الراوتر

**Files:** Create `src/page.rs`

**Interfaces:**
- Produces:
  - `pub struct Field { pub kind: String, pub name: String, pub value: String, pub checked: bool, pub options: Vec<(String, String)> }` (القيمة ثم النص)
  - `pub struct Form { pub action: String, pub fields: Vec<Field> }`
  - `pub fn forms(html: &str) -> Vec<Form>`
  - `pub fn rows(html: &str) -> Vec<Vec<String>>` (نص خلايا كل `<tr>`، بعد فك HTML entities)

القارئ يتحمل علامات تنصيص مفردة أو مزدوجة أو غائبة، وأسماء tags بحروف كبيرة، ويتجاهل محتوى `<script>`.

- [ ] **Step 1:** اختبار `reads_the_delete_form` على النموذج المعروف من الراوتر: `action == "form2WlAc.cgi"`، والحقول بالترتيب `totalNum` و`deleteSelFilterMac` و`deleteAllFilterMac` و`submit.htm?wlactrl.htm`.
- [ ] **Step 2:** اختبار `reads_the_chosen_option` لقائمة `select`، واختبار `cell_text_is_plain`: الخلية `<b>Tom &amp; هاتف</b>` تعطي `Tom & هاتف`.
- [ ] **Step 3:** `cargo test page` يفشل، ثم التنفيذ، ثم ينجح.
- [ ] **Step 4:** Commit: `feat: read forms and tables of the router`

### Task 3: الاتصال بالراوتر

**Files:** Create `src/router.rs`, `tests/router.rs`, `tests/fake/mod.rs`

**Interfaces:**
- Consumes: `Mac`, `page::{forms, rows}`
- Produces:
  - `pub enum Mode { Off, AllowListed, DenyListed }`
  - `pub struct Device { pub name: String, pub ip: String, pub mac: Mac, pub is_wireless: bool }`
  - `pub struct State { pub mode: Mode, pub can_add: bool, pub list: Vec<Mac>, pub devices: Vec<Device> }`
  - `pub enum RouterError { WrongPassword, Unreachable, UnexpectedPage, NotConfirmed, Refused(String) }` مع `Display`
  - `Router::connect(ip: Ipv4Addr, user: String, password: String) -> Result<Router, RouterError>`
  - `state(&self)`, `add(&self, Mac)`, `remove(&self, Mac)`, `set_mode(&self, Mode)`: كلها `-> Result<State, RouterError>`

- [ ] **Step 1: صفحة حقيقية.** بعد تسجيل دخول المستخدم في Chrome، تُسجّل أسماء حقول نموذج الإضافة والوضع من `wlactrl.htm`، وأعمدة `wlclients.htm` و`dhcpclients.htm`. تُكتب fixtures في `tests/fake/` بعناوين وأسماء وهمية. **إذا كانت الإضافة غير ممكنة والوضع Disable، يتوقف التنفيذ ويُسأل المستخدم.**
- [ ] **Step 2:** راوتر وهمي على `TcpListener` بـ HTTP/1.0: يتحقق من Basic Auth، ويحفظ القائمة والوضع، ويسجل كل POST، ويمكنه رفض التعديل بصمت أو قطع الاتصال.
- [ ] **Step 3:** اختبارات في `tests/router.rs`:
  - `adds_and_removes`: القائمة بعد `add` فيها العنوان، وبعد `remove` ليس فيها.
  - `duplicate_is_refused`: `Refused`، وعدد POST صفر.
  - `wrong_password`: `WrongPassword`.
  - `silent_failure_is_not_success`: `NotConfirmed`.
  - `lost_connection_after_post`: `NotConfirmed`، وعدد POST واحد.
  - `expired_login_is_not_retried`: `WrongPassword`، وعدد POST لا يزيد عن واحد.
  - `strange_page_sends_nothing`: `UnexpectedPage`، وعدد POST صفر.
  - `public_address_is_refused`: `connect(8.8.8.8, ..)` يعطي `Refused` بدون اتصال.
- [ ] **Step 4:** `cargo test --test router` يفشل، ثم التنفيذ: `ureq` بـ `timeout_global` 8 ثوان و`proxy(None)` و`max_redirects(0)` و`http_status_as_error(false)`. كل POST يعيد إرسال الحقول المخفية كما جاءت من الصفحة. ثم ينجح الاختبار.
- [ ] **Step 5:** Commit: `feat: change the access list and verify it`

### Task 4: قواعد الحماية

**Files:** Create `src/guard.rs`

**Interfaces:**
- Consumes: `Mac`, `State`, `Mode`
- Produces:
  - `pub fn wifi_macs() -> anyhow::Result<Vec<Mac>>`: كروت الواي فاي المتصلة، من `GetAdaptersAddresses`
  - `pub enum Verdict { Allowed, Confirm(Vec<Device>), Blocked(&'static str) }`
  - `pub fn check_mode(state: &State, mode: Mode, own: &[Mac]) -> Verdict`
  - `pub fn check_remove(state: &State, mac: Mac, own: &[Mac]) -> Verdict`

- [ ] **Step 1:** اختبارات:
  - السماح وعنوان الكمبيوتر خارج القائمة: `Blocked`.
  - السماح وعنوانه في القائمة: `Confirm` بأجهزة الواي فاي غير الموجودة فيها فقط.
  - السماح والكمبيوتر على كابل (`own` فارغة): `Confirm`.
  - حذف عنوان الكمبيوتر في وضع السماح: `Blocked`، وحذف غيره: `Confirm`.
  - وضع المنع وعنوان الكمبيوتر في القائمة: `Blocked`.
  - Off: `Allowed`.
- [ ] **Step 2:** `cargo test guard` يفشل، ثم التنفيذ، ثم ينجح. إذا فشلت `wifi_macs()`، تمنع الواجهة وضع السماح وتعرض السبب.
- [ ] **Step 3:** Commit: `feat: keep this computer on the Wi-Fi`

### Task 5: الواجهة

**Files:** Create `src/main.rs`, `src/window.rs`, `src/worker.rs`. Copy `theme.rs`, `arabic.rs`, `assets/Inter.ttf`, `assets/Phosphor.ttf` وملفي الترخيص من AS OCR Tools.

**Interfaces:**
- Consumes: كل ما سبق
- Produces: `window::show() -> anyhow::Result<()>`، و`worker::{Request, Reply}` عبر `mpsc`

- [ ] **Step 1:** نسخ `theme.rs` بعد حذف `Settings` و`Glass` و`floating_surface`: تصبح `apply(ctx, arabic_font)`، واللون `ACCENTS[0]`. اختبارات `theme` و`arabic` المنسوخة تنجح.
- [ ] **Step 2:** النافذة: شريط العنوان، وأزرار الإغلاق، والقائمة الجانبية المتحركة، و`draw_group` و`draw_row` بنفس مقاسات AS OCR Tools.
- [ ] **Step 3:** صفحة Connection: Enter يتصل، وخانة السر `password(true)`، وتُفرّغ بعد الاتصال.
- [ ] **Step 4:** صفحتا Devices وAccess list حسب رسم الـ spec. أثناء تنفيذ طلب، الأزرار معطلة ويظهر spinner. الأسماء العربية عبر `arabic::layout()`.
- [ ] **Step 5:** نافذة تأكيد لـ `Confirm` تعرض الأجهزة التي ستنفصل، ورسالة بدون زر متابعة لـ `Blocked`.
- [ ] **Step 6:** اختبار `password_is_not_printed`: ناتج `format!("{request:?}")` لطلب الاتصال لا يحتوي كلمة السر.
- [ ] **Step 7:** تشغيل البرنامج على الراوتر الوهمي (`cargo run --example fake_router`، والبرنامج يقبل `127.0.0.1` في debug فقط)، وتصوير الصفحات الثلاث ومقارنتها بنافذة AS OCR Tools.
- [ ] **Step 8:** Commit: `feat: add the window`

### Task 6: النسخة النهائية والراوتر الحقيقي

**Files:** Create `README.md`, `.cargo/config.toml` (`crt-static`)

- [ ] **Step 1:** `cargo fmt --check` و`cargo clippy --all-targets -- -D warnings` و`cargo test`: كلها تنجح.
- [ ] **Step 2:** `cargo build --release`، ثم تشغيل `RouterMac.exe` بضغطة والتأكد من عدم ظهور console.
- [ ] **Step 3: بإذن المستخدم.** المستخدم يسجل الدخول في البرنامج. تُسجّل القائمة والوضع، ثم يُضاف `02:00:00:00:00:01`، ويُتأكد منه في صفحة الراوتر، ثم يُحذف، ويُتأكد أن كل شيء رجع كما كان. لا يُفعّل وضع السماح في هذا الاختبار.
- [ ] **Step 4:** Commit: `docs: add README`

بقاء القائمة بعد إعادة تشغيل الراوتر يُختبر فقط إذا وافق المستخدم على إعادة التشغيل، لأنها تقطع الإنترنت.
