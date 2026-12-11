<?php

// Freezes the clock for google/auth. It reads the time with an unqualified `time()` call from inside its own
// namespace, so a function of that name there is found first. With a frozen clock the assertion it signs (the
// `iat` and `exp` claims, and the signature with them) is the same at every run, and the port can sign the
// same assertion.

namespace Google\Auth;

const FROZEN_TIME = 1767225600; // 2026-01-01T00:00:00+00:00

function time(): int
{
    return FROZEN_TIME;
}
