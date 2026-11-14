-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorPlusNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
