-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/all/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
