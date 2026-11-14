-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextReplaceSimpleA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"bar"}}
