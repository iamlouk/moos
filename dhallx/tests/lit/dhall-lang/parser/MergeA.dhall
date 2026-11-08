-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeA.dhall | FileCheck %s

-- CHECK: {{merge x y}}
