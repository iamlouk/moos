-- RUN: %dhall --parse %lang/tests/parser/success/fieldsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] foo = [{] bar = [{] baz = 1 [}] [}] [}]\.foo\.bar\.baz}}
