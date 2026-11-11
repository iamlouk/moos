-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalIsZeroA.dhall | FileCheck %s

-- CHECK: {{Natural/isZero}}
