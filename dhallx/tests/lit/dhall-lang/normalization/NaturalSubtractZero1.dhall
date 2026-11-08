-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/NaturalSubtractZero1A.dhall | FileCheck %s

-- CHECK: {{Natural/subtract 0}}
