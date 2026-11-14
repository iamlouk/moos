-- RUN: %dhall --parse %lang/tests/parser/success/unit/AnnotationA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(x : T\)}}
