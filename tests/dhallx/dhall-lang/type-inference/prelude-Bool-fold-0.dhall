-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/fold/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
