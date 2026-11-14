-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/fold/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
