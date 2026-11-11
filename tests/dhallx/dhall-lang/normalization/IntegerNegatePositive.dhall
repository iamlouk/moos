-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegatePositiveA.dhall | FileCheck %s

-- CHECK: {{-3}}
