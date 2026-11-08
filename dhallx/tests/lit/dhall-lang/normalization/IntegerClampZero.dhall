-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampZeroA.dhall | FileCheck %s

-- CHECK: {{0}}
