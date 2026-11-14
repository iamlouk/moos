-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorOrNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
