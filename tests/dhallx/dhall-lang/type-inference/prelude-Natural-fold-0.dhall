-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Natural/fold/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
