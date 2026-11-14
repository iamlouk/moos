-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"💥💥💥"}}
