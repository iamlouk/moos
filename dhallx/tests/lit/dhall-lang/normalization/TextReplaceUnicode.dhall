-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceUnicodeA.dhall | FileCheck %s

-- CHECK: {{"💥💥💥"}}
