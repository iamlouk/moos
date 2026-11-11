-- RUN: %dhall --parse %lang/tests/parser/success/unit/SomeXYZA.dhall | FileCheck %s

-- CHECK: {{Some x y z}}
