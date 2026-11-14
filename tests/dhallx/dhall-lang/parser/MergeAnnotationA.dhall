-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeAnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{merge x y : t}}
