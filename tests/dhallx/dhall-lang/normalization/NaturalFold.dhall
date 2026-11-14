-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalFoldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/fold}}
