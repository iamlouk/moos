-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/null/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
