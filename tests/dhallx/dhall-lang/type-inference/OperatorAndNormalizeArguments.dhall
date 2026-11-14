-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorAndNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
