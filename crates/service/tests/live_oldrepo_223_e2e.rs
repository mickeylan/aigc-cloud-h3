//! 场景25实操：旧库只读导出的现成素材，不生成新图片、不挂关键帧。
use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};
use manju_service::{state::{AppState, Settings}, worker};
use schema::{Db, models::SceneDraft};

#[test]
#[ignore = "付费生成场景25，显式运行"]
fn live_oldrepo_223_video() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().to_path_buf();
    let input: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(".local/shot223/input.json")).unwrap()).unwrap();
    let keys = std::fs::read_to_string(root.join(".local/keys.env")).unwrap();
    let key = |name: &str| -> String {
        keys.lines().find_map(|l| l.trim().trim_start_matches("export ").strip_prefix(&format!("{name}=")).map(|v|v.trim().trim_matches('"').trim_matches('\'').to_string())).expect("缺少 API key")
    };
    let run = root.join(".local/demo_run").join(format!("223-{}",chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&run).unwrap();
    println!("运行目录 {}",run.display());
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    rt.block_on(async {
        let db=Db::open(&run.join("manju.db")).await.unwrap();
        let mut settings=Settings::default();
        settings.qishu_api_key=key("QISHU_API_KEY");
        settings.text_api_key=key("MINIMAX_API_KEY");
        let state=AppState {db,data_dir:run.clone(),settings:Arc::new(tokio::sync::RwLock::new(settings))};
        let now=manju_service::now_iso();
        state.db.create_project("p1","李小虎","16:9",&now).await.unwrap();
        let mut cast=Vec::new();
        for r in input["references"].as_array().unwrap().iter().filter(|r|r["role"]=="subject") {
            let name=r["name"].as_str().unwrap();
            state.db.create_character(&schema::models::Character {id:name.into(),project_id:"p1".into(),name:name.into(),..Default::default()},&now).await.unwrap();
            cast.push((name.to_string(),"visible".to_string()));
        }
        let ep=state.db.upsert_episode("e1","p1",1,"第1集","","",10,1,&now).await.unwrap();
        let draft=SceneDraft {id:"s223".into(), title:input["title"].as_str().unwrap().into(),prompt_zh:input["content"].as_str().unwrap().into(),duration_secs:10,location:input["location"].as_str().unwrap().into(),dialogues_json:input["dialogues"].to_string(),props_json:"[]".into(),cast,..Default::default()};
        state.db.replace_episode_scenes(&ep,"","真人写实风格，90年代中国城市江湖题材",&[draft],&now).await.unwrap();
        for (i,r) in input["references"].as_array().unwrap().iter().enumerate() {
            let name=r["name"].as_str().unwrap();
            let dest=run.join(format!("ref_{}.jpg",i+1));
            let status=std::process::Command::new("ffmpeg").args(["-y","-v","error","-i",r["path"].as_str().unwrap(),"-vf","scale='min(1600,iw)':-2:flags=lanczos","-q:v","3"]).arg(&dest).status().unwrap();
            assert!(status.success());
            let role=r["role"].as_str().unwrap();
            let label=if role=="subject" {format!("{name} 四视图")} else {name.to_string()};
            if role=="subject" {
                state.db.sync_character_references(name,Some(&dest.to_string_lossy()),&label,&now).await.unwrap();
            } else {
                state.db.add_reference(&format!("r{i}"),"s223",role,&dest.to_string_lossy(),&label,&now).await.unwrap();
            }
            println!("Picture {}: {} ({role})",i+1,label);
        }
        let refs=state.db.list_references("s223").await.unwrap();
        assert_eq!(refs.len(),4);
        for (i,r) in refs.iter().enumerate().take(3) {
            assert_eq!(r.character_id.as_deref(),input["references"][i]["name"].as_str());
        }
        println!("开始编写提示词（总限时600秒），尚未提交视频");
        let started=Instant::now();
        let build=tokio::time::timeout(Duration::from_secs(600),worker::build_request(&state,"s223"));
        tokio::pin!(build);
        let (request,sent)=loop {
            tokio::select! {
                result=&mut build => break result.expect("提示词编写超过600秒；未提交视频").unwrap(),
                _=tokio::time::sleep(Duration::from_secs(60)) => println!("提示词链仍在执行，已耗时{}秒，尚未提交视频",started.elapsed().as_secs()),
            }
        };
        assert_eq!(request.references.len(),4);
        assert_eq!(request.duration_secs,10);
        use sha2::{Digest,Sha256};
        use base64::Engine;
        let mut evidence=Vec::new();
        for (i,r) in request.references.iter().enumerate() {
            let bytes=base64::engine::general_purpose::STANDARD.decode(r.asset.data_uri.split_once(',').unwrap().1).unwrap();
            assert_eq!(bytes,std::fs::read(run.join(format!("ref_{}.jpg",i+1))).unwrap());
            if i<3 { assert!(sent.lines().any(|l|l.starts_with(&format!("<Subject {}>",i+1)) && l.contains(&format!("<Picture {}>",i+1)))); }
            evidence.push(serde_json::json!({"picture":i+1,"name":input["references"][i]["name"],"role":r.role,"sent_sha256":format!("{:x}",Sha256::digest(&bytes))}));
        }
        std::fs::write(run.join("bindings.json"),serde_json::to_string_pretty(&evidence).unwrap()).unwrap();
        std::fs::write(run.join("prompt_sent.txt"),&sent).unwrap();
        println!("提示词完成 {}秒，绑定断言通过",started.elapsed().as_secs());
        // 提示词验收阶段只跑文本链，明确在创建候选/提交视频之前返回。
        if std::env::var("SHOT223_PROMPT_ONLY").as_deref() == Ok("1") {
            assert!(!sent.contains("〔P") && !sent.contains("[P01]"));
            println!("PROMPT_ONLY 完成；未创建视频候选、未提交视频任务");
            return;
        }
        let id=worker::create_pending_candidate(&state,"s223",&sent).await.unwrap();
        for _ in 0..120 {
            let actions=worker::tick(&state,None).await;
            let c=state.db.get_candidate(&id).await.unwrap();
            println!("{}秒 status={} job={:?} {:?}",started.elapsed().as_secs(),c.status,c.provider_job_id,actions);
            assert!(!matches!(c.status.as_str(),"failed"|"cancelled"),"生成失败：{:?}",c.error);
            if c.status=="completed" {
                let output=root.join(".local/live_223.mp4");
                std::fs::copy(c.file_path.unwrap(),&output).unwrap();
                println!("完成 {}",output.display());
                return;
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
        panic!("轮询达到30分钟，请查询原任务，不要重复提交");
    });
}
