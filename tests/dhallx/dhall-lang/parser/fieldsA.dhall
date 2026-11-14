-- RUN: %dhall --parse %lang/tests/parser/success/fieldsA.dhall | FileCheck %s

-- CHECK: {{[{] foo = [{] bar = [{] baz = 1 [}] [}] [}]\.foo\.bar\.baz}}
