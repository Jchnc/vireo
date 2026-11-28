//! RSpec against a project written for the purpose.

use super::{Explorer, Project, available, line_of};
use crate::testing::model::Status;

const MATH: &str = "def add(a, b)
  a + b
end
";

const SPEC: &str = r#"require_relative '../math'

RSpec.describe 'math' do
  it 'adds' do
    expect(add(2, 2)).to eq(4)
  end

  it 'fails on purpose' do
    expect(add(2, 2)).to eq(5), 'two and two are four'
  end

  context 'division' do
    it 'is skipped', skip: 'not on this machine' do
    end

    it 'is pending' do
      pending 'later'
      expect(add(1, 1)).to eq(3)
    end

    it 'prints something' do
      puts 'hello from a passing test'
    end
  end

  [[1, 1, 2], [3, 3, 7]].each do |a, b, want|
    it "adds #{a} and #{b}" do
      expect(add(a, b)).to eq(want)
    end
  end

  it 'is slow' do
    sleep 0.4
  end

  it 'raises' do
    raise ArgumentError, 'boom'
  end
end
"#;

fn project() -> Project {
    let project = Project::new("ruby");
    project
        .write(".rspec", "--require spec_helper\n")
        .write("spec/spec_helper.rb", "# nothing to set up\n")
        .write("math.rb", MATH)
        .write("spec/math_spec.rb", SPEC);
    project
}

#[test]
#[ignore = "runs RSpec, which may not be installed"]
fn a_rspec_project_is_listed_run_and_read() {
    if !available(&["ruby", "rspec"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "rspec");
    assert_eq!(explorer.tree().len(), 9, "{:#?}", explorer.tree());

    let ran = explorer.run_all();

    assert_eq!(ran.len(), 1);
    assert_ne!(ran[0].code, Some(0), "{}", ran[0].said());
    let status = |id: &str| explorer.status(&format!("./spec/math_spec.rb[{id}]"));
    assert_eq!(status("1:1"), Status::Passed, "{}", explorer.summary());
    assert_eq!(status("1:2"), Status::Failed);
    assert_eq!(status("1:3:1"), Status::Skipped);
    assert_eq!(status("1:3:2"), Status::Skipped);
    assert_eq!(status("1:3:3"), Status::Passed);
    assert_eq!(status("1:4"), Status::Passed);
    assert_eq!(status("1:5"), Status::Failed);
    assert_eq!(status("1:7"), Status::Failed);
    let failure = explorer
        .outcome("./spec/math_spec.rb[1:2]")
        .failure
        .clone()
        .expect("a failure");
    assert!(
        failure.message.contains("two and two are four"),
        "{failure:?}"
    );
    let place = failure.place.expect("a place");
    assert!(place.path.ends_with("math_spec.rb"), "{place:?}");
    assert!(place.path.contains("ruby project"), "{place:?}");
    assert!(!place.path.contains("./"), "{place:?}");
    assert_eq!(place.line, line_of(SPEC, "two and two are four"));
    let raised = explorer
        .outcome("./spec/math_spec.rb[1:7]")
        .failure
        .clone()
        .expect("a failure");
    assert!(raised.message.contains("boom"), "{raised:?}");
    assert_eq!(
        raised.place.map(|place| place.line),
        Some(line_of(SPEC, "raise ArgumentError"))
    );
    assert!(
        explorer
            .outcome("./spec/math_spec.rb[1:6]")
            .took
            .is_some_and(|took| took.as_millis() >= 350),
        "{}",
        explorer.summary()
    );
}

#[test]
#[ignore = "runs RSpec, which may not be installed"]
fn some_rspec_examples_are_run_alone_by_their_ids() {
    if !available(&["ruby", "rspec"]) {
        return;
    }
    let project = project();
    let mut explorer = Explorer::list(project.path(), "rspec");

    let ran = explorer.run_filters(&["./spec/math_spec.rb[1:1]", "./spec/math_spec.rb[1:4]"]);

    assert_eq!(ran[0].code, Some(0), "{}", ran[0].said());
    assert_eq!(explorer.status("./spec/math_spec.rb[1:1]"), Status::Passed);
    assert_eq!(explorer.status("./spec/math_spec.rb[1:4]"), Status::Passed);
    assert_eq!(explorer.status("./spec/math_spec.rb[1:2]"), Status::NotRun);
}
