-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegateNegativeA.dhall | FileCheck %s

-- CHECK: {{7}}
