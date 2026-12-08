use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::model_providers;
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use mycelium_proto::api::{PrivacySettings, SpeechProvider};
use uuid::Uuid;

pub async fn privacy_of(state: &AppState, owner: Uuid) -> ApiResult<PrivacySettings> {
    let speech_to_text_provider = model_providers::speech_model(state, owner).await?.map(|(provider, model)| SpeechProvider { provider_id: provider.id, name: provider.name, model });

    let speech_to_text_local = crate::local_speech::local_of(state, owner).await?;

    Ok(PrivacySettings { speech_to_text_provider, speech_to_text_local })
}

pub async fn get_privacy(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<PrivacySettings>> {
    Ok(Json(privacy_of(&state, user.id).await?))
}
