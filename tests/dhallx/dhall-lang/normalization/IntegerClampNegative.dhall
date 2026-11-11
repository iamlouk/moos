-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampNegativeA.dhall | FileCheck %s

-- CHECK: {{0}}
