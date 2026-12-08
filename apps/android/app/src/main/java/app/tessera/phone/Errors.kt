package app.tessera.phone

import uniffi.tessera_mobile.PhoneException

/** What went wrong, in words for the owner. */
val PhoneException.why: String
    get() = when (this) {
        is PhoneException.NotPaired -> "This phone is not paired with a library."
        is PhoneException.Refused -> why
        is PhoneException.Offline -> why
        is PhoneException.Invalid -> why
        is PhoneException.Storage -> why
        is PhoneException.Busy -> "Already sending."
    }
