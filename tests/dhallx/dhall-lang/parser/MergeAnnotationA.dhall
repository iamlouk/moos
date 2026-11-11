-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeAnnotationA.dhall | FileCheck %s

-- CHECK: {{merge x y : t}}
