-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/head/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}
