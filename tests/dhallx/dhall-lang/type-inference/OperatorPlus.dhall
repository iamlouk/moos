-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorPlusA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
