-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/show}}
