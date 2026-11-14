-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/fold/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
