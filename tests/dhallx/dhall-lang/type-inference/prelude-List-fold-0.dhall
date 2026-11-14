-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/fold/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
