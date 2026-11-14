-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorListConcatenateA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List Bool}}
