-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type -> Type}}
