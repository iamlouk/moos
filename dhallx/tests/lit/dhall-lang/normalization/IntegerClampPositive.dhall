-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerClampPositiveA.dhall | FileCheck %s

-- CHECK: {{5}}
