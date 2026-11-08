-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractFromZeroA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> 0}}
