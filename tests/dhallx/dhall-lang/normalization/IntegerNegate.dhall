-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegateA.dhall | FileCheck %s

-- CHECK: {{Integer/negate}}
