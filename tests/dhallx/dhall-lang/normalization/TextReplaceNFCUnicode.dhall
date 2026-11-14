-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceNFCUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"👩‍👩‍👧‍👦"}}
