-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorPlusNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Natural}}
