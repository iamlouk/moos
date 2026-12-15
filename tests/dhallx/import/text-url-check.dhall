-- RUN: %dhall --check < %s | FileCheck %s
-- a `text:` import typechecks as Text
-- CHECK: Text
text:./data/example.txt
