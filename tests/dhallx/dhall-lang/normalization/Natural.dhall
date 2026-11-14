-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
