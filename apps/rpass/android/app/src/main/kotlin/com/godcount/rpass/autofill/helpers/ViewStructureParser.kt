package com.godcount.rpass.autofill.helpers

import android.app.assist.AssistStructure
import android.app.assist.AssistStructure.ViewNode
import android.os.Build
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.Objects

private const val USERNAME = View.AUTOFILL_HINT_USERNAME
private const val PASSWORD = View.AUTOFILL_HINT_PASSWORD
private const val EMAIL = "email"
private const val OTP = "otp"

class ViewStructureParser(structure: AssistStructure) {
    companion object {
        const val APPLICATION_ID_POPUP_WINDOW = "PopupWindow:"

        val AUTOFILL_USERNAME_FIELD = arrayOf("login", "username", "user", "userid", "account")
        val AUTOFILL_EMAIL_FIELD = arrayOf("emailaddress", "email", "mail")
        val AUTOFILL_OTP_FIELD =
            arrayOf("otp", "totp", "2faappotpcode", "one-time-code", "one-time-password")

        val ATTRIBUTES_USERNAME_FIELD = arrayOf("账号", "帐号", "用户", "手机号", "手机号码")
        val ATTRIBUTES_EMAIL_FIELD = arrayOf("邮箱", "电子邮件")
        val ATTRIBUTES_OTP_FIELD = arrayOf(
            "2fa", "2fpin", "app_otp", "app_totp", "idvpin", "mfa", "mfacode",
            "otpcode", "totppin", "two-factor", "twofa", "twofactor", "verification_pin"
        )

    }

    var packageName: String? = structure.activityComponent?.packageName
    var webDomain: String? = null
    var webScheme: String? = null
    var fields = HashMap<String, AutofillId>()

    private val inputFields = mutableListOf<InputField>()

    init {
        for (i in 0 until structure.windowNodeCount) {
            val window = structure.getWindowNodeAt(i)
            val title = window.title?.toString().orEmpty().substringBefore('/')
            if (title.contains(APPLICATION_ID_POPUP_WINDOW)) continue
            if (packageName == null) packageName = title.takeIf { it.isNotBlank() }
            val root = window.rootViewNode
            collectInputs(root, FormScope(root))
        }
        selectActiveForm()
    }

    fun canAutofill(): Boolean = PASSWORD in fields || OTP in fields

    fun toAutofillMetadata(manual: Boolean?): AutofillMetadata {
        return AutofillMetadata(fields.keys, manual, packageName, webDomain, webScheme)
    }

    fun debugParse(): HashMap<AutofillId, String> {
        val formNumbers = mutableMapOf<FormScope, Int>()
        return inputFields.associateTo(LinkedHashMap()) { input ->
            val formNumber = formNumbers.getOrPut(input.scope) { formNumbers.size + 1 }
            val selected = input.rule.fieldKey?.let { fields[it] } == input.id
            input.id to input.debugDescription(formNumber, selected)
        }
    }

    private fun collectInputs(node: ViewNode, parentScope: FormScope) {
        if (node.visibility != View.VISIBLE) return

        val tag = node.htmlInfo?.tag?.lowercase(Locale.ROOT)
        val scope = parentScope.resolve(node, tag)
        val id = node.autofillId
        if (id != null && node.isTextInput(tag)) {
            val attributes = node.inputAttributes()
            val formId = attributes["form"]?.takeIf { it.isNotBlank() }
            val inputScope = if (formId == null) scope else scope.copy(formId = formId)
            val rule = FieldClassifier.classify(node, attributes)
            inputFields += InputField(id, node, inputScope, rule)
        }
        for (index in 0 until node.childCount) {
            collectInputs(node.getChildAt(index), scope)
        }
    }

    private fun selectActiveForm() {
        val enabledInputs = inputFields.filter { it.node.isEnabled }
        val focusedInputs = enabledInputs.filter { it.node.isFocused }
        if (focusedInputs.size > 1) return

        val forms = enabledInputs.groupBy { it.scope }
        val activeScope = focusedInputs.singleOrNull()?.scope
            ?: forms.entries.singleOrNull { (_, inputs) -> inputs.any { it.rule.isCredential } }?.key
            ?: return

        webDomain = activeScope.domain
        webScheme = activeScope.scheme
        for ((id, _, _, rule) in FormSelector(forms.getValue(activeScope)).select()) {
            rule.fieldKey?.let { fields[it] = id }
        }
    }
}

private data class FormScope(
    val root: ViewNode,
    val domain: String? = null,
    val scheme: String? = null,
    val formId: String? = null,
) {
    fun resolve(node: ViewNode, tag: String?): FormScope {
        val childDomain = node.webDomain?.takeIf { it.isNotBlank() } ?: domain
        val explicitScheme = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            node.webScheme?.takeIf { it.isNotBlank() }
        } else null
        val childScheme = explicitScheme ?: scheme.takeIf { childDomain == domain }
        val newScope = tag == "form" || tag == "iframe" || node.className?.endsWith("WebView") == true
        return when {
            newScope -> FormScope(node, childDomain, childScheme)
            childDomain != domain || childScheme != scheme -> copy(domain = childDomain, scheme = childScheme)
            else -> this
        }
    }
}

private data class InputField(
    val id: AutofillId,
    val node: ViewNode,
    val scope: FormScope,
    val rule: FieldRule,
)

private fun ViewNode.isTextInput(tag: String?): Boolean {
    return !(tag != null && tag != "input") && when (autofillType) {
        View.AUTOFILL_TYPE_TEXT -> true
        View.AUTOFILL_TYPE_NONE -> tag == "input" || inputType != InputType.TYPE_NULL || !autofillHints.isNullOrEmpty()
        else -> false
    }
}

private fun ViewNode.inputAttributes(): Map<String, String> {
    val attributes = htmlInfo?.attributes ?: return emptyMap()
    val result = mutableMapOf<String, String>()
    for (attribute in attributes) {
        val key = attribute.first?.lowercase(Locale.ROOT) ?: continue
        when (key) {
            "id", "name", "type", "placeholder", "aria-label", "autocomplete", "inputmode",
            "form", "disabled", "readonly", "maxlength", "minlength", "required" ->
                result[key] = attribute.second.orEmpty().trim()
        }
    }
    return result
}

private enum class FieldRule(val fieldKey: String? = null, val score: Int = 0) {
    DISABLED, UNSUPPORTED, NEW_OR_CONFIRM_PASSWORD, NON_LOGIN, SINGLE_CHARACTER, GENERIC_CODE, UNKNOWN,
    OTP_HINT(OTP, 110),
    PASSWORD_HINT(PASSWORD, 105),
    EMAIL_HINT(EMAIL, 100),
    USERNAME_HINT(USERNAME, 100),
    OTP_KEYWORD(OTP, 95),
    PASSWORD_INPUT(PASSWORD, 90),
    EMAIL_INPUT(EMAIL, 85),
    EMAIL_IDENTIFIER(EMAIL, 65),
    USERNAME_IDENTIFIER(USERNAME, 65),
    EMAIL_LABEL(EMAIL, 60),
    USERNAME_LABEL(USERNAME, 60),
    GENERIC_INPUT(USERNAME, 1);

    val isCredential get() = fieldKey == PASSWORD || fieldKey == OTP
    val isAccount get() = fieldKey == EMAIL || fieldKey == USERNAME
}

private object FieldClassifier {
    private val supportedHtmlTypes = setOf(null, "", "text", "tel", "number", "email", "password")
    private val wordBoundary = Regex("(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])|[^a-zA-Z0-9一-龥]+")
    private val whitespace = Regex("\\s+")
    private val nonLoginPattern = Regex(
        """\b(search|query|captcha|coupon|promo|invite|invitation|referral|postal|zip|cvv|cvc|sms|smsotp|""" +
            """credit card|card number|email otp|full name|first name|last name|display name|nickname)\b""" +
            """|搜索|查询|图形码|图形验证码|图片验证码|短信|手机验证码|邮箱验证码|邀请码|优惠码|邮编|姓名|昵称"""
    )
    private val newPasswordPattern = Regex(
        """\b(new|confirm|repeat|retype|verify) ?(password|passwd|pwd|pass)\b""" +
            """|\b(password|passwd|pwd) ?(again|confirm|confirmation|repeat)\b|新密码|确认密码|重复密码|再次输入密码"""
    )
    private val otpPattern = Regex(
        """\b(otp|totp|2fa|mfa|two factor|one time (code|password)|authenticator|""" +
            """verification (code|pin)|verify code|auth code)\b|动态口令|动态密码|身份验证码|两步验证|双重验证"""
    )
    private val genericCodePattern = Regex("""\b(code|token)\b|验证码""")
    private val usernamePattern = Regex("""\b(user ?(name|id)|user|login|log in|account|mobile|phone|tel)\b""")
    private val emailPattern = Regex("""\b(e ?mail|mail)\b""")

    fun classify(node: ViewNode, attributes: Map<String, String>): FieldRule {
        val htmlType = attributes["type"]?.lowercase(Locale.ROOT)
        if (!node.isEnabled || "disabled" in attributes || "readonly" in attributes) return FieldRule.DISABLED
        if (htmlType !in supportedHtmlTypes) return FieldRule.UNSUPPORTED
        if (attributes["maxlength"] == "1" ||
            (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P && node.maxTextLength == 1)
        ) return FieldRule.SINGLE_CHARACTER

        val hints = node.autofillHints.orEmpty().map { it.trim().lowercase(Locale.ROOT) } +
            attributes["autocomplete"].orEmpty().lowercase(Locale.ROOT).split(whitespace)
        val names = listOfNotNull(node.idEntry, attributes["id"], attributes["name"])
        val identifiers = names.map(::normalize)
        val labels = listOfNotNull(
            node.hint, node.contentDescription?.toString(), attributes["placeholder"], attributes["aria-label"]
        ).map(::normalize)
        val terms = identifiers + labels

        if (hints.any { it == "newusername" || newPasswordPattern.containsMatchIn(normalize(it)) } ||
            terms.any(newPasswordPattern::containsMatchIn)
        ) return FieldRule.NEW_OR_CONFIRM_PASSWORD
        if (hints.any(::isNonLoginHint) || terms.any(nonLoginPattern::containsMatchIn)) return FieldRule.NON_LOGIN

        matchHints(hints)?.let { return it }
        val inputRule = matchInputType(node, htmlType)
        val otpIdentifier = names.any { it.lowercase(Locale.ROOT) in ViewStructureParser.ATTRIBUTES_OTP_FIELD }
        if (otpIdentifier || terms.any(otpPattern::containsMatchIn)) return FieldRule.OTP_KEYWORD
        if (inputRule == FieldRule.PASSWORD_INPUT) return inputRule
        if (inputRule != FieldRule.EMAIL_INPUT && terms.any(genericCodePattern::containsMatchIn)) {
            return FieldRule.GENERIC_CODE
        }

        return when {
            inputRule == FieldRule.EMAIL_INPUT -> inputRule
            identifiers.any(::isEmail) -> FieldRule.EMAIL_IDENTIFIER
            labels.any(::isEmail) -> FieldRule.EMAIL_LABEL
            identifiers.any(::isUsername) -> FieldRule.USERNAME_IDENTIFIER
            labels.any(::isUsername) -> FieldRule.USERNAME_LABEL
            "tel" in hints -> FieldRule.GENERIC_INPUT
            else -> inputRule ?: FieldRule.UNKNOWN
        }
    }

    private fun normalize(value: String) = wordBoundary.replace(value, " ").lowercase(Locale.ROOT).trim()

    private fun isNonLoginHint(hint: String): Boolean =
        hint.startsWith("smsotp") || hint.startsWith("emailotp") || hint.startsWith("cc-") ||
            hint.startsWith("creditcard") || hint == "postal-code" || hint == "postalcode" ||
            hint == "name" || hint.startsWith("personname") || hint == "given-name" || hint == "family-name"

    private fun isEmail(term: String) =
        emailPattern.containsMatchIn(term) || ViewStructureParser.ATTRIBUTES_EMAIL_FIELD.any(term::contains)

    private fun isUsername(term: String) =
        usernamePattern.containsMatchIn(term) || ViewStructureParser.ATTRIBUTES_USERNAME_FIELD.any(term::contains)

    private fun matchHints(hints: List<String>): FieldRule? = when {
        hints.any { it in ViewStructureParser.AUTOFILL_OTP_FIELD } -> FieldRule.OTP_HINT
        hints.any { it == "password" || it == "current-password" || it == "currentpassword" } -> FieldRule.PASSWORD_HINT
        hints.any { it in ViewStructureParser.AUTOFILL_USERNAME_FIELD } -> FieldRule.USERNAME_HINT
        hints.any { it in ViewStructureParser.AUTOFILL_EMAIL_FIELD } -> FieldRule.EMAIL_HINT
        else -> null
    }

    private fun matchInputType(node: ViewNode, htmlType: String?): FieldRule? {
        val inputClass = node.inputType and InputType.TYPE_MASK_CLASS
        val variation = node.inputType and InputType.TYPE_MASK_VARIATION
        val nativeRule = when (inputClass) {
            InputType.TYPE_CLASS_TEXT -> when (variation) {
                InputType.TYPE_TEXT_VARIATION_PASSWORD,
                InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD,
                InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD -> FieldRule.PASSWORD_INPUT
                InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS,
                InputType.TYPE_TEXT_VARIATION_WEB_EMAIL_ADDRESS -> FieldRule.EMAIL_INPUT
                InputType.TYPE_TEXT_VARIATION_NORMAL,
                InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT -> FieldRule.GENERIC_INPUT
                else -> null
            }
            InputType.TYPE_CLASS_NUMBER -> when (variation) {
                InputType.TYPE_NUMBER_VARIATION_PASSWORD -> FieldRule.PASSWORD_INPUT
                InputType.TYPE_NUMBER_VARIATION_NORMAL -> FieldRule.GENERIC_INPUT
                else -> null
            }
            InputType.TYPE_CLASS_PHONE -> FieldRule.GENERIC_INPUT
            else -> null
        }
        return when {
            htmlType == "password" || nativeRule == FieldRule.PASSWORD_INPUT -> FieldRule.PASSWORD_INPUT
            htmlType == "email" || nativeRule == FieldRule.EMAIL_INPUT -> FieldRule.EMAIL_INPUT
            htmlType != null || inputClass == InputType.TYPE_NULL -> FieldRule.GENERIC_INPUT
            else -> nativeRule
        }
    }
}

private class FormSelector(private val inputs: List<InputField>) {
    private val focusedIndex = inputs.indices.firstOrNull { inputs[it].node.isFocused }

    fun select(): List<InputField> {
        val preferred = focusedIndex?.let { index ->
            when {
                inputs[index].rule.isCredential -> index
                inputs[index].rule.isAccount -> nextCredential(index) ?: return emptyList()
                else -> return emptyList()
            }
        }
        var passwordIndex = selectCredential(PASSWORD, preferred)
        var otpIndex = selectCredential(OTP, preferred)
        if (passwordIndex != null && otpIndex != null && !isSameLogin(passwordIndex, otpIndex)) {
            if (preferred == otpIndex) passwordIndex = null else otpIndex = null
        }

        val credentialIndex = passwordIndex ?: otpIndex ?: return emptyList()
        val accountIndex = selectAccount(credentialIndex)
        val selected = listOfNotNull(accountIndex, passwordIndex, otpIndex)
        if (focusedIndex != null && focusedIndex !in selected) return emptyList()
        return selected.map(inputs::get)
    }

    private fun nextCredential(accountIndex: Int): Int? =
        (accountIndex + 1 until inputs.size).firstOrNull { inputs[it].rule.isCredential }

    private fun selectCredential(fieldKey: String, preferred: Int?): Int? {
        if (preferred != null && inputs[preferred].rule.fieldKey == fieldKey) return preferred
        val candidates = inputs.indices.filter { inputs[it].rule.fieldKey == fieldKey }
        val highestScore = candidates.maxOfOrNull { inputs[it].rule.score } ?: return null
        return candidates.singleOrNull { inputs[it].rule.score == highestScore }
    }

    private fun isSameLogin(passwordIndex: Int, otpIndex: Int): Boolean =
        passwordIndex < otpIndex && (passwordIndex + 1 until otpIndex).none {
            val rule = inputs[it].rule
            rule.isCredential || rule.isAccount && rule != FieldRule.GENERIC_INPUT
        }

    private fun selectAccount(credentialIndex: Int): Int? {
        val previousCredential = (0 until credentialIndex).lastOrNull { inputs[it].rule.isCredential }
        val startIndex = (previousCredential ?: -1) + 1
        val isPassword = inputs[credentialIndex].rule.fieldKey == PASSWORD
        val candidates = (startIndex until credentialIndex).filter { index ->
            val rule = inputs[index].rule
            val adjacentToPassword = isPassword && index + 1 == credentialIndex
            rule.isAccount && (rule != FieldRule.GENERIC_INPUT || adjacentToPassword)
        }
        return candidates.maxWithOrNull(
            compareBy(
                { it == focusedIndex && inputs[it].rule != FieldRule.GENERIC_INPUT },
                { inputs[it].rule.score },
                { it }
            )
        )
    }
}

private fun InputField.debugDescription(formNumber: Int, selected: Boolean): String = buildString {
    appendLine("[${rule.fieldKey ?: "ignored"}] ${rule.name} score=${rule.score} selected=$selected")
    appendLine("form=$formNumber focused=${node.isFocused} enabled=${node.isEnabled} id=$id")
    appendLine("autofillType=${node.autofillType} hints=${node.autofillHints.orEmpty().joinToString()}")
    append("inputType=${node.inputType} (0x${node.inputType.toString(16)})")
    append(" class=${node.inputType and InputType.TYPE_MASK_CLASS}")
    appendLine(" variation=${node.inputType and InputType.TYPE_MASK_VARIATION}")
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) appendLine("maxLength=${node.maxTextLength}")
    if (scope.domain != null) appendLine("webDomain=${scope.domain} webScheme=${scope.scheme}")
    node.hint?.let { appendLine("hint=${it.take(100)}") }
    node.htmlInfo?.let { html ->
        append("html=<${html.tag}>")
        for ((name, value) in node.inputAttributes()) {
            if (rule.isCredential && (name == "placeholder" || name == "aria-label")) continue
            append(" $name=${value.take(100)}")
        }
    }
}

data class AutofillMetadata(
    val fieldTypes: Set<String>,
    val manual: Boolean?,
    val packageName: String?,
    val webDomain: String?,
    val webScheme: String?,
) {
    companion object {
        fun fromJsonString(json: String) =
            JSONObject(json).run {
                AutofillMetadata(
                    fieldTypes = optJSONArray("fieldTypes")?.map { array, index ->
                        array.getString(index)
                    }?.toSet() ?: HashSet(),
                    manual = get("manual") as? Boolean,
                    packageName = get("packageName") as? String,
                    webDomain = get("webDomain") as? String,
                    webScheme = get("webScheme") as? String,
                )
            }
    }

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is AutofillMetadata) return false
        return packageName == other.packageName &&
                webDomain == other.webDomain &&
                webScheme == other.webScheme &&
                fieldTypes == other.fieldTypes
    }

    override fun hashCode(): Int {
        return Objects.hash(packageName, webDomain, webScheme, fieldTypes)
    }

    fun toMap(): Map<Any, Any?> = mapOf(
        "fieldTypes" to fieldTypes.toList(),
        "manual" to manual,
        "packageName" to packageName,
        "webDomain" to webDomain,
        "webScheme" to webScheme,
    )

    fun toJsonString(): String = JSONObject(toMap()).toString()
}

fun <T> JSONArray.map(f: (array: JSONArray, index: Int) -> T): List<T> {
    return (0 until length()).map { index ->
        f(this, index)
    }
}


