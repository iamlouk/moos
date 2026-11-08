-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTextConcatenateA.dhall | FileCheck %s

-- CHECK: {{Text}}
