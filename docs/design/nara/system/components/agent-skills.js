const AgentSkills=(()=>{
  const h=(...args)=>React.createElement(...args);
  const parts={auto:SkillAccess.Automatic,project:SkillAccess.Project,pick:SkillSelection.Story,
    evidence:SkillEvidence.Trace,bot:SkillAccess.Script,work:SkillEvidence.Work,evaluation:SkillEvidence.Compare,testing:SkillEvaluation.View};
  function View({model}){
    const {sample,current}=model;
    return h("section",{className:sample.composer?"flowBody":"flowBody flowPanel","data-part":"skill-example","data-section":sample.section,"data-case":current},
      h(parts[sample.section],{model}));
  }
  return NaraFlows.register({screen:"agentSkills",param:"skillCase",initial:"pickPair",name:"스킬 선택과 전달",group:"작업",
    description:"프로젝트에서 허용한 자료, 이번 요청에 고른 항목, 작업자가 실제로 받은 내용과 결과를 나눠서 확인해요.",
    subject:"고객 안내문 준비",request:"고객 의견을 정리하고 다음 안내문을 써 줘.",cases:SkillSamples.cases,View});
})();
