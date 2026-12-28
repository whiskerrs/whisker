package rs.whisker.modules.input

import android.text.InputType
import org.junit.Assert.assertEquals
import org.junit.Test

class InputTraitsTest {
    private fun type(
        keyboardType: KeyboardType,
        multiline: Boolean = false,
        secure: Boolean = false,
        capitalize: AutoCapitalize = AutoCapitalize.None,
        autocorrect: Boolean = false,
        suggestions: Boolean = true,
    ) = inputType(keyboardType, multiline, secure, capitalize, autocorrect, suggestions)

    @Test
    fun textKeyboardsCarryEveryFlag() {
        for (keyboard in listOf(KeyboardType.Default, KeyboardType.Email, KeyboardType.Url)) {
            val plain = type(keyboard)
            val flagged = type(keyboard, multiline = true, capitalize = AutoCapitalize.Words, autocorrect = true, suggestions = false)
            assertEquals(InputType.TYPE_CLASS_TEXT, plain and InputType.TYPE_MASK_CLASS)
            assertEquals(
                InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                    InputType.TYPE_TEXT_FLAG_CAP_WORDS or
                    InputType.TYPE_TEXT_FLAG_AUTO_CORRECT or
                    InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS,
                flagged xor plain,
            )
        }
    }

    @Test
    fun numberKeyboardsKeepTheMeaningOfTheirOwnFlags() {
        val decimal = InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
        assertEquals(decimal, type(KeyboardType.Decimal))
        assertEquals(InputType.TYPE_CLASS_NUMBER, type(KeyboardType.Number, capitalize = AutoCapitalize.Words))
        assertEquals(InputType.TYPE_CLASS_PHONE, type(KeyboardType.Phone, capitalize = AutoCapitalize.Characters))
    }

    @Test
    fun aPasswordOfDigitsIsAPassword() {
        assertEquals(
            InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD,
            type(KeyboardType.Number, secure = true),
        )
    }
}
