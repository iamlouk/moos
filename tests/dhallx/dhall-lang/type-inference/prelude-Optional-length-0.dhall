-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/length/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
