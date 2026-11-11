-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceNFCUnicodeA.dhall | FileCheck %s

-- CHECK: {{"👩‍👩‍👧‍👦"}}
