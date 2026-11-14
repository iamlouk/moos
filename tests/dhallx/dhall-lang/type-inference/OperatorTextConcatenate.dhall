-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTextConcatenateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}
