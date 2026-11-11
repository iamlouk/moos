-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegateZeroA.dhall | FileCheck %s

-- CHECK: {{0}}
