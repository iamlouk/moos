-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorListConcatenateNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool}}
