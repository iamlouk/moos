-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusOneAndOneA.dhall | FileCheck %s

-- CHECK: {{2}}
