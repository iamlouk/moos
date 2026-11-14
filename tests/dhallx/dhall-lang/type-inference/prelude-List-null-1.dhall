-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/null/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Bool}}
