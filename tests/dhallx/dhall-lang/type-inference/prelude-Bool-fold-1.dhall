-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Bool/fold/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
