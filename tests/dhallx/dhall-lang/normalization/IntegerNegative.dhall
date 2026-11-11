-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerNegativeA.dhall | FileCheck %s

-- CHECK: {{-1}}
