-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalIsZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural/isZero}}
