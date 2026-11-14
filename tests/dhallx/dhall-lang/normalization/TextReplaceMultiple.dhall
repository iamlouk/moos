-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceMultipleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"barbazbar"}}
