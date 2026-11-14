-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTextConcatenateNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
