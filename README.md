<img src="assets/icon.png" width="96" alt="">

# AS Router

**[تحميل آخر إصدار](https://github.com/aymanprocessor/AS-Router/releases/latest)**: ملف `as-router.exe` واحد، بدون تثبيت.

برنامج ويندوز يضيف عناوين MAC إلى قائمة الواي فاي في راوتر D-Link DSL-224 ويحذفها، بدون فتح صفحة الراوتر.
يغيّر صفحة Advanced Wireless ← Access Control، وهي تتحكم في أجهزة الواي فاي فقط، وليس المتصلة بكابل.

- كلمة السر في الذاكرة فقط، إلا إذا اختار المستخدم Save. عندها يحفظها Windows Credential Manager مشفرة لحساب Windows، باسم `AS Router`، ولا تُكتب في أي ملف.
- أسماء الأجهزة التي يكتبها المستخدم في `%APPDATA%\AS Router\names.txt`، ولا تصل إلى الراوتر.
- لا تظهر رسالة نجاح إلا بعد قراءة القائمة من الراوتر والتأكد من التعديل.
- قبل أي تعديل يفصل جهازًا، يعرض البرنامج الأجهزة ويطلب تأكيدًا. ويمنع فصل الكمبيوتر نفسه.
- يسأل GitHub عن إصدار جديد عند التشغيل، ويمكن إيقاف ذلك من About. لا يثبّت شيئًا إلا بضغطة، وبعد التأكد من توقيع الملف.
- صفحة الراوتر HTTP بدون تشفير، فكلمة السر تمر مكشوفة داخل الشبكة المحلية.

## الأوامر

```
cargo build --release            # target/release/as-router.exe
cargo test                       # على راوتر وهمي، بدون الراوتر الحقيقي
cargo run --example fake_router  # راوتر وهمي لتجربة الواجهة
cargo run --example inspect -- 192.168.1.1 admin   # يعرض شكل صفحات الراوتر، بدون أي تعديل
```

إذا كان مسار المشروع طويلًا وظهر الخطأ LNK1104، اضبط `CARGO_TARGET_DIR` على مجلد قصير.

## إصدار جديد

1. غيّر `version` في `Cargo.toml`، واكتب الجديد في `docs/RELEASE_NOTES.md`، ثم commit.
2. ارفع الـ commit، ثم الـ tag باسم `v<version>`.
3. يختبر `.github/workflows/release.yml` البرنامج ويبنيه، ثم يوقّعه `scripts/release.ps1` وتظهر صفحة الإصدار.

مفتاح التوقيع السري في GitHub secret باسم `UPDATE_KEY`. إذا ضاع، لن تستطيع النسخ المثبتة التحديث. ولا تغيّر `PUBLIC_KEY` في `src/update.rs`.

الواجهة والخطوط من AS OCR Tools. خط Inter برخصة OFL، وأيقونات Phosphor برخصة MIT.

رخصة البرنامج MIT.
